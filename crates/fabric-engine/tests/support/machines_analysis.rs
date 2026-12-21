//! Analysis of single-machine models (NUMA hosts, fill-in templates, service machines) for tests
//! that verify a machine by what it must satisfy instead of by a saved expansion (RT-ARCH-809).
//! Everything reads the built `FabricDef` and the INPUT files (specification JSON, Tcl) that
//! supply the machine's authored facts.
use fabric_model::{internal_topology::ComponentKind, FabricDef};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every specification component of a design manifest, by id (an input, not saved output).
pub fn manifest_specs(manifest: &Path) -> BTreeMap<String, Value> {
    let dir = manifest.parent().unwrap();
    let m: Value = serde_json::from_slice(&std::fs::read(manifest).unwrap()).unwrap();
    let mut out = BTreeMap::new();
    for file in m["specifications"].as_array().unwrap() {
        let path = dir.join(file.as_str().unwrap());
        let doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for c in doc["components"].as_array().unwrap() {
            out.insert(c["id"].as_str().unwrap().to_owned(), c.clone());
        }
    }
    out
}

/// The `rack_units` literal of a specification component.
pub fn spec_rack_units(spec: &Value) -> Option<u32> {
    spec["facts"]["rack_units"]["value"]["literal"]
        .as_u64()
        .map(|v| v as u32)
}

/// `set_property RT_RACK_U <n> [get_cells <path>]` lines of a Tcl constraint file, with `foreach`
/// loops over brace lists expanded. Returns cell path -> U.
pub fn tcl_rack_u(tcl: &str) -> BTreeMap<String, u32> {
    tcl_property(tcl, "RT_RACK_U")
        .into_iter()
        .map(|(k, v)| (k, v.parse().unwrap()))
        .collect()
}

/// `set_property RT_POSITION_MM {x y z} [get_cells <path>]`: cell path -> [x, y, z] millimetres.
pub fn tcl_position_mm(tcl: &str) -> BTreeMap<String, [f64; 3]> {
    tcl_property(tcl, "RT_POSITION_MM")
        .into_iter()
        .map(|(k, v)| {
            let n: Vec<f64> = v
                .trim_matches(|c| c == '{' || c == '}')
                .split_whitespace()
                .map(|s| s.parse().unwrap())
                .collect();
            (k, [n[0], n[1], n[2]])
        })
        .collect()
}

fn tcl_property(tcl: &str, property: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut foreach: Option<Vec<String>> = None;
    for line in tcl.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("foreach owner {") {
            let list = rest.split('}').next().unwrap();
            foreach = Some(list.split_whitespace().map(str::to_owned).collect());
            continue;
        }
        if line == "}" {
            foreach = None;
            continue;
        }
        let Some(rest) = line.strip_prefix(&format!("set_property {property} ")) else {
            continue;
        };
        let (value, cells) = rest.rsplit_once(" [get_cells ").unwrap();
        let cell = cells.trim_end_matches(']').to_owned();
        match (&foreach, cell.as_str()) {
            (Some(owners), "$owner") => {
                for owner in owners {
                    out.push((owner.clone(), value.to_owned()));
                }
            }
            _ => out.push((cell, value.to_owned())),
        }
    }
    out
}

/// Machine-scope invariants (no wiring, no invented hardware fact, consistent internal topology)
/// for a model whose computers are the machines. Returns the violations.
pub fn machine_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    if f.declares_external_network() {
        bad.push("declares an external network".into());
    }
    if !(f.switches.is_empty() && f.panels.is_empty()) {
        bad.push("a machine model has switches or panels".into());
    }
    if !(f.connections.is_empty() && f.connectors.is_empty()) {
        bad.push("a machine model has cables".into());
    }
    if !f.device_geometry.is_empty() {
        bad.push("device geometry is invented".into());
    }
    let computes: BTreeSet<&str> = f.computes.iter().map(|c| c.path.as_str()).collect();
    for c in &f.computes {
        if c.num_nics != 1 || c.num_nvlink_ports != 0 || c.ports.len() != 1 {
            bad.push(format!(
                "{} must have exactly one nic and no nvlink",
                c.path
            ));
        } else if c.ports[0].path != format!("{}/nic0", c.path) {
            bad.push(format!("{} port is {}", c.path, c.ports[0].path));
        }
        match f.device_hardware_facts.get(&c.path) {
            None => bad.push(format!("{} has no hardware-facts record", c.path)),
            Some(h) => {
                if h.inventory_complete
                    || h.capacity_bytes.is_some()
                    || h.configured_gpu_count.is_some()
                {
                    bad.push(format!("{} claims a known hardware fact", c.path));
                }
            }
        }
    }
    if let Some(internal) = &f.internal_topology {
        if let Err(e) = internal.validate_fabric(f) {
            bad.push(format!("internal topology invalid: {e}"));
        }
        let mut owners = BTreeSet::new();
        for i in &internal.instances {
            if !computes.contains(i.owner_path.as_str()) || !owners.insert(&i.owner_path) {
                bad.push(format!(
                    "instance owner {} is not a unique computer",
                    i.owner_path
                ));
            }
            let t = &i.topology;
            let ids: BTreeSet<&str> = t.components.iter().map(|c| c.id.as_str()).collect();
            if ids.len() != t.components.len() {
                bad.push(format!("{} has duplicate component ids", i.owner_path));
            }
            if !(t.links.is_empty() && t.resources.is_empty()) {
                bad.push(format!("{} claims OEM links or resources", i.owner_path));
            }
            for c in &t.components {
                if c.capacity_bytes.is_some()
                    || c.core_count.is_some()
                    || c.pcie.is_some()
                    || c.parent_component.is_some()
                    || c.forwarding.is_some()
                    || c.port_modes.values().any(|m| !m.is_empty())
                {
                    bad.push(format!("{} claims a known fact", c.id));
                }
            }
            if i.bindings.len() != 1 {
                bad.push(format!("{} must bind exactly its nic", i.owner_path));
            }
            for b in &i.bindings {
                let comp = t.components.iter().find(|c| c.id == b.endpoint.component);
                let port_ok = comp.is_some_and(|c| {
                    c.kind == ComponentKind::Nic
                        && b.endpoint
                            .port
                            .as_ref()
                            .is_some_and(|p| c.ports.contains(p))
                });
                if !port_ok {
                    bad.push(format!("{} binds a missing nic port", i.owner_path));
                }
                if b.fabric_port_path != format!("{}/nic0", i.owner_path) {
                    bad.push(format!("{} binds {}", i.owner_path, b.fabric_port_path));
                }
            }
        }
    }
    bad
}

/// NUMA invariants of every instance: sockets are declared, domains sit on declared sockets, every
/// cpu and memory component belongs to exactly one domain of its kind, no domain lists a foreign
/// component. `per_socket` is the authored domains-per-socket count (NPS4 = 4).
pub fn numa_violations(f: &FabricDef, sockets: usize, per_socket: usize) -> Vec<String> {
    let mut bad = Vec::new();
    let Some(internal) = &f.internal_topology else {
        return vec!["no internal topology".into()];
    };
    for i in &internal.instances {
        let t = &i.topology;
        let Some(numa) = &t.configured_numa else {
            bad.push(format!("{} has no NUMA", i.owner_path));
            continue;
        };
        if numa.sockets.len() != sockets {
            bad.push(format!(
                "{} has {} sockets",
                i.owner_path,
                numa.sockets.len()
            ));
        }
        let mut per: BTreeMap<&str, usize> = BTreeMap::new();
        let mut cpu_seen: BTreeMap<&str, usize> = BTreeMap::new();
        let mut mem_seen: BTreeMap<&str, usize> = BTreeMap::new();
        for d in &numa.domains {
            if !numa.sockets.contains(&d.socket_id) {
                bad.push(format!(
                    "domain {} is on unknown socket {}",
                    d.id, d.socket_id
                ));
            }
            *per.entry(&d.socket_id).or_default() += 1;
            let kind_ok = |ids: &[String], kind: ComponentKind| {
                ids.iter()
                    .all(|id| t.components.iter().any(|c| &c.id == id && c.kind == kind))
            };
            if !kind_ok(&d.cpu_components, ComponentKind::Cpu)
                || !kind_ok(&d.memory_components, ComponentKind::Memory)
            {
                bad.push(format!(
                    "domain {} lists a missing or foreign component",
                    d.id
                ));
            }
            for id in &d.cpu_components {
                *cpu_seen.entry(id).or_default() += 1;
            }
            for id in &d.memory_components {
                *mem_seen.entry(id).or_default() += 1;
            }
        }
        if numa
            .sockets
            .iter()
            .any(|s| per.get(s.as_str()) != Some(&per_socket))
        {
            bad.push(format!(
                "{} sockets do not each hold {per_socket} domains",
                i.owner_path
            ));
        }
        for c in &t.components {
            let seen = match c.kind {
                ComponentKind::Cpu => cpu_seen.get(c.id.as_str()),
                ComponentKind::Memory => mem_seen.get(c.id.as_str()),
                _ => continue,
            };
            if seen != Some(&1) {
                bad.push(format!("{} is in {seen:?} domains, not exactly one", c.id));
            }
        }
    }
    bad
}

/// The authored `numa` section of a specification (input) as expected
/// `(sockets, domain id -> (socket, cpu ids, memory ids))` with component ids under `prefix`.
pub type NumaFacts = (
    Vec<String>,
    BTreeMap<String, (String, Vec<String>, Vec<String>)>,
);

pub fn spec_numa(spec: &Value, prefix: &str) -> NumaFacts {
    let join = |list: &Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let parts: Vec<&str> = p["path"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap())
                    .collect();
                format!("{prefix}{}", parts.join("/"))
            })
            .collect()
    };
    let numa = &spec["numa"];
    let sockets = numa["sockets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_owned())
        .collect();
    let domains = numa["domains"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["id"].as_str().unwrap().to_owned(),
                (
                    d["socket_id"].as_str().unwrap().to_owned(),
                    join(&d["cpu"]),
                    join(&d["memory"]),
                ),
            )
        })
        .collect();
    (sockets, domains)
}

/// Compare the model's NUMA of every instance with the specification that authors it.
pub fn numa_spec_violations(
    f: &FabricDef,
    specs: &BTreeMap<String, Value>,
    prefix: &str,
) -> Vec<String> {
    let mut bad = Vec::new();
    let Some(internal) = &f.internal_topology else {
        return vec!["no internal topology".into()];
    };
    for i in &internal.instances {
        let Some(spec) = specs.get(&i.template) else {
            bad.push(format!(
                "{} template {} is not a specification",
                i.owner_path, i.template
            ));
            continue;
        };
        let (sockets, domains) = spec_numa(spec, prefix);
        let Some(numa) = &i.topology.configured_numa else {
            bad.push(format!("{} has no NUMA", i.owner_path));
            continue;
        };
        if numa.sockets != sockets {
            bad.push(format!(
                "{} sockets differ from the specification",
                i.owner_path
            ));
        }
        let got: BTreeMap<_, _> = numa
            .domains
            .iter()
            .map(|d| {
                (
                    d.id.clone(),
                    (
                        d.socket_id.clone(),
                        d.cpu_components.clone(),
                        d.memory_components.clone(),
                    ),
                )
            })
            .collect();
        if got != domains {
            bad.push(format!(
                "{} domains differ from the specification",
                i.owner_path
            ));
        }
    }
    bad
}

/// Apply every mutation to a clone of `f`; each must be reported by `check`.
pub fn assert_mutations_rejected(
    what: &str,
    f: &FabricDef,
    check: &dyn Fn(&FabricDef) -> Vec<String>,
    mutations: Vec<(&str, Box<dyn Fn(&mut FabricDef)>)>,
) {
    let clean = check(f);
    assert!(
        clean.is_empty(),
        "{what}: unmutated model has violations: {clean:?}"
    );
    for (name, mutate) in mutations {
        let mut wrong = f.clone();
        mutate(&mut wrong);
        assert!(
            !check(&wrong).is_empty(),
            "{what}: mutation `{name}` was not rejected"
        );
    }
}
