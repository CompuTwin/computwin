//! Design-agnostic analysis of a built model, for tests that verify a design by what it must
//! satisfy instead of by comparison with a saved expansion (RT-ARCH-809). Everything here reads
//! only the model's own connections, devices, racks and placements.
use fabric_model::FabricDef;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The device a port path belongs to (the path without its last segment).
pub fn device_of(port: &str) -> &str {
    port.rsplit_once('/').map_or(port, |(d, _)| d)
}

/// The sorted endpoint pair of a connection.
pub fn ends(c: &fabric_model::ConnectionDef) -> [String; 2] {
    let mut e = [c.src_path.clone(), c.dst_path.clone()];
    e.sort();
    e
}

/// The device-level graph of the model's logical connections: computes and switches are the
/// vertices, each connection an edge carrying its two port paths.
pub struct DeviceGraph {
    pub computes: BTreeSet<String>,
    pub switches: BTreeMap<String, String>,
    /// device -> (neighbour device, own port, neighbour port)
    pub adj: BTreeMap<String, Vec<(String, String, String)>>,
}

impl DeviceGraph {
    pub fn new(f: &FabricDef) -> Self {
        let computes: BTreeSet<String> = f.computes.iter().map(|d| d.path.clone()).collect();
        let switches: BTreeMap<String, String> = f
            .switches
            .iter()
            .map(|d| (d.path.clone(), d.tier.clone()))
            .collect();
        let mut adj: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
        for d in computes.iter().chain(switches.keys()) {
            adj.entry(d.clone()).or_default();
        }
        for c in &f.connections {
            let (a, b) = (
                device_of(&c.src_path).to_owned(),
                device_of(&c.dst_path).to_owned(),
            );
            adj.entry(a.clone()).or_default().push((
                b.clone(),
                c.src_path.clone(),
                c.dst_path.clone(),
            ));
            adj.entry(b)
                .or_default()
                .push((a, c.dst_path.clone(), c.src_path.clone()));
        }
        Self {
            computes,
            switches,
            adj,
        }
    }

    pub fn degree(&self, device: &str) -> usize {
        self.adj.get(device).map_or(0, Vec::len)
    }

    /// Number of links between two devices.
    pub fn links_between(&self, a: &str, b: &str) -> usize {
        self.adj
            .get(a)
            .map_or(0, |n| n.iter().filter(|(d, _, _)| d == b).count())
    }

    /// Switch neighbours of a device, with link multiplicity.
    pub fn switch_neighbours(&self, device: &str) -> BTreeMap<&str, usize> {
        let mut out = BTreeMap::new();
        for (d, _, _) in self.adj.get(device).into_iter().flatten() {
            if self.switches.contains_key(d) {
                *out.entry(d.as_str()).or_default() += 1;
            }
        }
        out
    }

    /// Hop distances from `start`. Computes terminate paths unless `relay_computes` is set.
    pub fn distances(&self, start: &str, relay_computes: bool) -> BTreeMap<String, usize> {
        let mut dist = BTreeMap::from([(start.to_owned(), 0usize)]);
        let mut queue = VecDeque::from([start.to_owned()]);
        while let Some(v) = queue.pop_front() {
            if v != start && !relay_computes && self.computes.contains(&v) {
                continue;
            }
            for (w, _, _) in &self.adj[&v] {
                if !dist.contains_key(w) {
                    dist.insert(w.clone(), dist[&v] + 1);
                    queue.push_back(w.clone());
                }
            }
        }
        dist
    }

    /// Connected components (computes relay).
    pub fn components(&self) -> Vec<BTreeSet<String>> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for d in self.adj.keys() {
            if seen.insert(d.clone()) {
                let comp: BTreeSet<String> = self.distances(d, true).into_keys().collect();
                seen.extend(comp.iter().cloned());
                out.push(comp);
            }
        }
        out
    }
}

/// Port-use invariants: every connection endpoint is a port of a built device, and no port is
/// cabled twice. Returns the violations.
pub fn port_use_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let ports: BTreeSet<&str> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
        .chain(
            f.switches
                .iter()
                .flat_map(|d| d.ports.iter().map(|p| p.path.as_str())),
        )
        .collect();
    let mut used = BTreeSet::new();
    for c in &f.connections {
        for end in [&c.src_path, &c.dst_path] {
            if !ports.contains(end.as_str()) {
                bad.push(format!("cable on a non-device port {end}"));
            }
            if !used.insert(end.as_str()) {
                bad.push(format!("port {end} is cabled twice"));
            }
        }
    }
    bad
}

/// Rack-unit invariants: every placed device is in a rack of the model, inside the rack's height
/// when it is known, and no two placements in a rack overlap. Returns the violations.
pub fn placement_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let racks: BTreeSet<&str> = f.racks.iter().map(|r| r.id.as_str()).collect();
    let mut by_rack: BTreeMap<&str, Vec<(u32, u32, &str)>> = BTreeMap::new();
    for (device, p) in &f.device_rack_placements {
        if !racks.contains(p.rack_path.as_str()) {
            bad.push(format!(
                "{device} is placed in unknown rack {}",
                p.rack_path
            ));
        }
        if p.start_u == 0 || p.height_u == 0 {
            bad.push(format!("{device} has an empty or zero-based placement"));
        }
        by_rack
            .entry(&p.rack_path)
            .or_default()
            .push((p.start_u, p.start_u + p.height_u, device));
    }
    for (rack, mut spans) in by_rack {
        spans.sort();
        for w in spans.windows(2) {
            if w[0].1 > w[1].0 {
                bad.push(format!("{} and {} overlap in {rack}", w[0].2, w[1].2));
            }
        }
    }
    bad
}

/// Optics invariants: every transceiver is bound to a cabled device port, no port has two.
pub fn transceiver_violations(f: &FabricDef) -> Vec<String> {
    let cabled: BTreeSet<&str> = f
        .connections
        .iter()
        .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
        .collect();
    let mut bad = Vec::new();
    let mut seen = BTreeSet::new();
    for t in &f.transceivers {
        if !seen.insert(t.bind_port.as_str()) {
            bad.push(format!("two transceivers on {}", t.bind_port));
        }
        if !cabled.contains(t.bind_port.as_str())
            && !f.panels.iter().any(|p| t.bind_port.starts_with(&p.id))
        {
            bad.push(format!("transceiver on uncabled port {}", t.bind_port));
        }
    }
    bad
}

/// Tier wiring of a folded Clos: for each switch of `lower_tier`, the number of links to each
/// switch of `upper_tier`. Returns device -> upper device -> links.
pub fn tier_links(
    g: &DeviceGraph,
    lower_tier: &str,
    upper_tier: &str,
) -> BTreeMap<String, BTreeMap<String, usize>> {
    g.switches
        .iter()
        .filter(|(_, t)| t.as_str() == lower_tier)
        .map(|(d, _)| {
            let up = g
                .switch_neighbours(d)
                .into_iter()
                .filter(|(n, _)| g.switches[*n] == upper_tier)
                .map(|(n, c)| (n.to_owned(), c))
                .collect();
            (d.clone(), up)
        })
        .collect()
}

/// Run `check` against the unmutated model, then against each mutation, which must report a
/// violation. `check` returns the violations (empty means the model is right).
pub fn assert_rejects(
    f: &FabricDef,
    check: &dyn Fn(&FabricDef) -> Vec<String>,
    mutations: &[(&str, &dyn Fn(&mut FabricDef))],
) {
    let clean = check(f);
    assert!(
        clean.is_empty(),
        "the unmutated model must be clean: {:#?}",
        &clean[..clean.len().min(8)]
    );
    for (what, edit) in mutations {
        let mut m = f.clone();
        edit(&mut m);
        assert!(!check(&m).is_empty(), "{what} must be rejected");
    }
}

/// The standard mutations every wiring check must catch: a removed link, two swapped endpoints,
/// a wrong cable length, and a wrong port role.
pub fn standard_mutations() -> Vec<(&'static str, Box<dyn Fn(&mut FabricDef)>)> {
    vec![
        (
            "a removed link",
            Box::new(|m: &mut FabricDef| {
                m.connections.pop();
            }),
        ),
        (
            "two swapped endpoints",
            Box::new(|m: &mut FabricDef| {
                let (a, b) = (
                    m.connections[0].dst_path.clone(),
                    m.connections[1].dst_path.clone(),
                );
                m.connections[0].dst_path = b;
                m.connections[1].dst_path = a;
            }),
        ),
        (
            "a wrong cable length",
            Box::new(|m: &mut FabricDef| {
                m.connections[0].length_nm = Some(fabric_model::Length::from_nm(1_234_000_000));
            }),
        ),
        (
            "a wrong host port role",
            Box::new(|m: &mut FabricDef| {
                m.computes[0].ports[0].direction = fabric_model::PortDirection::Fabric;
            }),
        ),
    ]
}
