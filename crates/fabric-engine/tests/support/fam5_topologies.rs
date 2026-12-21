//! Expected structure of the direct and Clos topologies, as formulas of each design's parameters
//! (RT-ARCH-809). `Expected::violations` compares a built model and its lowered graph with it, so a
//! mutated copy of the model can be fed to the same check.
#![allow(dead_code)]

use super::fam5_graph::{self as g, Cable};
use fabric_model::FabricDef;
use std::collections::{BTreeMap, BTreeSet};

/// The default values of the top module's parameters, read from the project's `design.v`.
pub fn design_parameters(relative: &str) -> BTreeMap<String, i64> {
    let text = std::fs::read_to_string(g::root().join(relative).join("design.v")).unwrap();
    let start =
        text.find("module design #(").expect("parameterized top") + "module design #(".len();
    let end = start + text[start..].find(");").expect("end of parameters");
    text[start..end]
        .split(',')
        .filter_map(|part| {
            let part = part.trim().trim_start_matches("parameter").trim();
            let (name, value) = part.split_once('=')?;
            Some((name.trim().to_owned(), value.trim().parse().ok()?))
        })
        .collect()
}

/// The structure a topology must have.
pub struct Expected {
    pub switches: Vec<String>,
    pub switch_ports: usize,
    pub computes: Vec<String>,
    pub compute_ports: usize,
    pub links: BTreeMap<[String; 2], Cable>,
    /// Graph distances (edges) between vertices, from the hop counts of the expected links.
    pub distances: Vec<(String, String, u32)>,
    /// NVLink incidences: one extra vertex and edge per port of an `nvlink` switch.
    pub incidences: usize,
}

impl Expected {
    pub fn violations(&self, f: &FabricDef) -> Vec<String> {
        let mut bad = Vec::new();
        let switches: BTreeSet<&str> = f.switches.iter().map(|d| d.path.as_str()).collect();
        let want: BTreeSet<&str> = self.switches.iter().map(String::as_str).collect();
        if switches != want || f.switches.len() != self.switches.len() {
            bad.push(format!(
                "switches are {} devices, expected {}",
                f.switches.len(),
                self.switches.len()
            ));
        }
        let computes: BTreeSet<&str> = f.computes.iter().map(|d| d.path.as_str()).collect();
        let want: BTreeSet<&str> = self.computes.iter().map(String::as_str).collect();
        if computes != want || f.computes.len() != self.computes.len() {
            bad.push(format!(
                "computes are {} devices, expected {}",
                f.computes.len(),
                self.computes.len()
            ));
        }
        if f.switches
            .iter()
            .any(|d| d.ports.len() != self.switch_ports)
        {
            bad.push(format!(
                "a switch does not have {} ports",
                self.switch_ports
            ));
        }
        if f.computes
            .iter()
            .any(|d| d.ports.len() != self.compute_ports)
        {
            bad.push(format!(
                "a computer does not have {} ports",
                self.compute_ports
            ));
        }
        bad.extend(g::model_violations(f));
        bad.extend(g::link_violations(f, &self.links));
        // Graph cardinality as formulas of the parameters: one vertex per port plus one crossbar
        // per switch; one edge per cable lane plus one crossbar edge per switch port.
        let vertices = self.switches.len() * (self.switch_ports + 1)
            + self.computes.len() * self.compute_ports
            + self.incidences;
        let lanes: u64 = self.links.values().map(|c| u64::from(c.positions)).sum();
        let edges = lanes + (self.switches.len() * self.switch_ports + self.incidences) as u64;
        match g::lower(f) {
            Err(error) => bad.push(format!("graph lowering: {error}")),
            Ok(lowered) => {
                if lowered.graph.num_vertices() != vertices as u64 {
                    bad.push(format!(
                        "graph has {} vertices, expected {vertices}",
                        lowered.graph.num_vertices()
                    ));
                }
                if lowered.graph.num_edges() != edges {
                    bad.push(format!(
                        "graph has {} edges, expected {edges}",
                        lowered.graph.num_edges()
                    ));
                }
                bad.extend(g::distance_violations(&lowered.graph, &self.distances));
            }
        }
        bad.extend(g::graph_violations(f));
        bad
    }
}

fn port(device: &str, index: usize) -> String {
    format!("{device}/p{index}")
}

/// Extra checks each topology's tests apply on top of the generic ones: the independent
/// device-level graph of the expected links, from which distances come.
fn device_hops(devices: &[String], links: &[(usize, usize)]) -> Vec<Vec<u32>> {
    let mut adj = vec![Vec::new(); devices.len()];
    for &(a, b) in links {
        adj[a].push(b);
        adj[b].push(a);
    }
    (0..devices.len()).map(|s| g::hops_from(&adj, s)).collect()
}

/// An N-dimensional torus (every dimension wrapped) of identical switches. Node index is mixed
/// radix with dimension 0 fastest; node `n` dimension `d` has attachment `base + 2d` ("+") mated
/// with attachment `base + 2d + 1` ("-") of its successor in that dimension
/// (`libraries/topologies/torus_lattice.v`). Optionally one computer per node attaches NIC 0 to
/// the node's attachment 0.
pub struct Torus {
    pub dims: Vec<usize>,
    pub port_base: usize,
    pub switch_ports: usize,
    pub link: Cable,
    /// Switch device path of node `n`.
    pub switch: Box<dyn Fn(usize) -> String>,
    /// Computer device path and its attach cable, if each node has a computer.
    pub computer: Option<(Box<dyn Fn(usize) -> String>, Cable)>,
}

impl Torus {
    pub fn nodes(&self) -> usize {
        self.dims.iter().product()
    }
    fn coordinate(&self, node: usize, d: usize) -> usize {
        (node / self.dims[..d].iter().product::<usize>()) % self.dims[d]
    }
    /// Ring distance between two nodes, summed over dimensions.
    pub fn distance(&self, a: usize, b: usize) -> u32 {
        (0..self.dims.len())
            .map(|d| {
                let delta = self.coordinate(a, d).abs_diff(self.coordinate(b, d));
                delta.min(self.dims[d] - delta) as u32
            })
            .sum()
    }
    pub fn expected(&self) -> Expected {
        let n = self.nodes();
        let switches: Vec<String> = (0..n).map(&*self.switch).collect();
        let mut links = BTreeMap::new();
        let mut pairs = Vec::new();
        for node in 0..n {
            for d in 0..self.dims.len() {
                let stride: usize = self.dims[..d].iter().product();
                let successor = if self.coordinate(node, d) + 1 < self.dims[d] {
                    node + stride
                } else {
                    node - (self.dims[d] - 1) * stride
                };
                links.insert(
                    g::link(
                        port(&switches[node], self.port_base + 2 * d),
                        port(&switches[successor], self.port_base + 2 * d + 1),
                    ),
                    self.link,
                );
                pairs.push((node, successor));
            }
        }
        let hops = device_hops(&switches, &pairs);
        let mut distances = Vec::new();
        let mut computes = Vec::new();
        if let Some((computer, cable)) = &self.computer {
            let names: Vec<String> = (0..n).map(computer).collect();
            for node in 0..n {
                links.insert(
                    g::link(format!("{}/nic0", names[node]), port(&switches[node], 0)),
                    *cable,
                );
            }
            // NIC to NIC: two attach cables, one cable per ring hop, two edges per switch walked.
            for a in 0..n {
                for b in 0..n {
                    if a != b {
                        let h = self.distance(a, b);
                        assert_eq!(h, hops[a][b], "ring distance formula and link graph agree");
                        distances.push((
                            format!("{}/nic0", names[a]),
                            format!("{}/nic0", names[b]),
                            3 * h + 4,
                        ));
                    }
                }
            }
            computes = names;
        }
        Expected {
            switches,
            switch_ports: self.switch_ports,
            computes,
            compute_ports: 1,
            links,
            distances,
            incidences: 0,
        }
    }
}

/// The boolean hypercube of `2^n` identical switches: dimension `d` of node `v` is port `d`, mated
/// with port `d` of `v ^ (1 << d)` (`libraries/topologies/hypercube.v`).
pub struct Hypercube {
    pub dimensions: usize,
    pub switch_ports: usize,
    pub link: Cable,
    pub switch: Box<dyn Fn(usize) -> String>,
}

impl Hypercube {
    pub fn expected(&self) -> Expected {
        let n = 1usize << self.dimensions;
        let switches: Vec<String> = (0..n).map(&*self.switch).collect();
        let mut links = BTreeMap::new();
        for v in 0..n {
            for d in 0..self.dimensions {
                if v & (1 << d) == 0 {
                    links.insert(
                        g::link(port(&switches[v], d), port(&switches[v ^ (1 << d)], d)),
                        self.link,
                    );
                }
            }
        }
        // Hamming distance between nodes; the last port is wired to nothing (only the first
        // `dimensions` ports are), so from it to the other switch's last port: two edges in the first and each later switch, one per cable: 3h + 2.
        let mut distances = Vec::new();
        for a in 0..n {
            for b in 0..n {
                if a != b {
                    distances.push((
                        port(&switches[a], self.switch_ports - 1),
                        port(&switches[b], self.switch_ports - 1),
                        3 * (a ^ b).count_ones() + 2,
                    ));
                }
            }
        }
        Expected {
            switches,
            switch_ports: self.switch_ports,
            computes: Vec::new(),
            compute_ports: 0,
            links,
            distances,
            incidences: 0,
        }
    }
}

/// Distances between the last (unwired) port of each pair of switches, from the hop counts of an
/// independent graph of the expected links: `3h + 2` edges.
fn switch_distances(
    switches: &[String],
    ports: usize,
    pairs: &[(usize, usize)],
) -> Vec<(String, String, u32)> {
    let hops = device_hops(switches, pairs);
    let mut out = Vec::new();
    for a in 0..switches.len() {
        for b in 0..switches.len() {
            if a != b && hops[a][b] != u32::MAX {
                out.push((
                    port(&switches[a], ports - 1),
                    port(&switches[b], ports - 1),
                    3 * hops[a][b] + 2,
                ));
            }
        }
    }
    out
}

/// A folded three-tier Clos of `pods` pods with `H = K/2` edge and `H` aggregation switches each
/// and `H * H` cores (`libraries/topologies/clos.v`). The wrapper puts edge uplinks on ports
/// `8 + a`, aggregation downlinks on ports `e` and uplinks on `8 + c`, core downlinks on port
/// `pod`: edge `(p, e)` uplink `a` goes to aggregation `(p, a)` port `e`; aggregation `(p, a)`
/// uplink `c` goes to core `a * H + c` port `p`.
pub struct Clos {
    pub k: usize,
    pub pods: usize,
    pub switch_ports: usize,
    pub uplink_base: usize,
    pub local: Cable,
    pub fabric: Cable,
}

impl Clos {
    fn h(&self) -> usize {
        self.k / 2
    }
    pub fn expected(&self) -> Expected {
        let h = self.h();
        let edge = |p: usize, e: usize| format!("pods[{p}]/edges[{e}]/edge");
        let agg = |p: usize, a: usize| format!("pods[{p}]/aggregators[{a}]/aggregation");
        let core = |c: usize| format!("cores[{c}]/core");
        let mut switches = Vec::new();
        let mut index = BTreeMap::new();
        let mut add = |name: String, switches: &mut Vec<String>| {
            index.insert(name.clone(), switches.len());
            switches.push(name);
        };
        for p in 0..self.pods {
            for e in 0..h {
                add(edge(p, e), &mut switches);
            }
            for a in 0..h {
                add(agg(p, a), &mut switches);
            }
        }
        for c in 0..h * h {
            add(core(c), &mut switches);
        }
        let mut links = BTreeMap::new();
        let mut pairs = Vec::new();
        for p in 0..self.pods {
            for e in 0..h {
                for a in 0..h {
                    links.insert(
                        g::link(port(&edge(p, e), self.uplink_base + a), port(&agg(p, a), e)),
                        self.local,
                    );
                    pairs.push((index[&edge(p, e)], index[&agg(p, a)]));
                }
            }
            for a in 0..h {
                for c in 0..h {
                    links.insert(
                        g::link(
                            port(&agg(p, a), self.uplink_base + c),
                            port(&core(a * h + c), p),
                        ),
                        self.fabric,
                    );
                    pairs.push((index[&agg(p, a)], index[&core(a * h + c)]));
                }
            }
        }
        let distances = switch_distances(&switches, self.switch_ports, &pairs);
        Expected {
            switches,
            switch_ports: self.switch_ports,
            computes: Vec::new(),
            compute_ports: 0,
            links,
            distances,
            incidences: 0,
        }
    }
}

/// A dragonfly: `groups` groups of `routers` fully meshed routers, `links_per_pair` global links
/// between every two groups, and `endpoints` single-NIC servers per group spread round-robin over
/// the routers (`libraries/topologies/dragonfly.v`, `local_endpoints.v`). Local link `(a, b)` of a
/// group uses port `b - 1` of router `a` and port `a` of router `b`; global link `l` of groups
/// `a < b` sits on router `((a + b) * links_per_pair + l) % routers` at the next free global port of
/// each side; endpoint `e` attaches to router `e % routers` at port
/// `routers - 1 + global_ports + e / routers`.
pub struct Dragonfly {
    pub groups: usize,
    pub routers: usize,
    pub links_per_pair: usize,
    pub global_ports: usize,
    pub endpoints: usize,
    pub switch_ports: usize,
    pub local: Cable,
    pub global: Cable,
    pub endpoint: Cable,
}

impl Dragonfly {
    /// Global ports already taken on `router` of `group` by links to groups before `before_peer`.
    fn global_slot(&self, group: usize, before_peer: usize, router: usize) -> usize {
        let mut n = 0;
        for peer in 0..before_peer {
            if peer != group {
                for l in 0..self.links_per_pair {
                    if ((group + peer) * self.links_per_pair + l) % self.routers == router {
                        n += 1;
                    }
                }
            }
        }
        n
    }
    pub fn expected(&self) -> Expected {
        let router = |g: usize, r: usize| format!("groups[{g}]/routers[{r}]/router");
        let server = |g: usize, e: usize| format!("groups[{g}]/endpoints[{e}]/server");
        let mut switches = Vec::new();
        for gr in 0..self.groups {
            for r in 0..self.routers {
                switches.push(router(gr, r));
            }
        }
        let at = |gr: usize, r: usize| gr * self.routers + r;
        let local_ports = self.routers - 1;
        let network_ports = local_ports + self.global_ports;
        let mut links = BTreeMap::new();
        let mut pairs = Vec::new();
        let mut computes = Vec::new();
        for gr in 0..self.groups {
            for a in 0..self.routers {
                for b in a + 1..self.routers {
                    links.insert(
                        g::link(port(&router(gr, a), b - 1), port(&router(gr, b), a)),
                        self.local,
                    );
                    pairs.push((at(gr, a), at(gr, b)));
                }
            }
            for e in 0..self.endpoints {
                computes.push(server(gr, e));
                links.insert(
                    g::link(
                        format!("{}/nic0", server(gr, e)),
                        port(
                            &router(gr, e % self.routers),
                            network_ports + e / self.routers,
                        ),
                    ),
                    self.endpoint,
                );
            }
        }
        for a in 0..self.groups {
            for b in a + 1..self.groups {
                for l in 0..self.links_per_pair {
                    let r = ((a + b) * self.links_per_pair + l) % self.routers;
                    links.insert(
                        g::link(
                            port(&router(a, r), local_ports + self.global_slot(a, b, r)),
                            port(&router(b, r), local_ports + self.global_slot(b, a, r)),
                        ),
                        self.global,
                    );
                    pairs.push((at(a, r), at(b, r)));
                }
            }
        }
        let distances = switch_distances(&switches, self.switch_ports, &pairs);
        Expected {
            switches,
            switch_ports: self.switch_ports,
            computes,
            compute_ports: 1,
            links,
            distances,
            incidences: 0,
        }
    }
}

/// A leaf-spine fabric stated by tier populations and per-device link structure, for designs whose
/// cable ordering follows a vendor panel schedule: every device of a tier has the stated number of
/// links to devices of a neighbouring tier, spread over the stated number of distinct devices with
/// the same number of links to each.
pub struct Tiered {
    pub computes: usize,
    pub compute_ports: usize,
    /// (tier, device count, ports per device)
    pub tiers: Vec<(&'static str, usize, usize)>,
    /// (tier a, tier b, cables, lane positions, length mm): cables between the two tiers; a cable
    /// through panels is its trunk plus the patch cords at each end.
    pub classes: Vec<(&'static str, &'static str, usize, u16, u64)>,
    /// (tier, neighbouring tier, links per device, distinct neighbours, links per neighbour)
    pub rules: Vec<(&'static str, &'static str, usize, usize, usize)>,
    /// Isolated fabric planes: groups of the model's ports reachable from computer ports.
    pub planes: usize,
}

impl Tiered {
    fn tier_of(f: &FabricDef) -> BTreeMap<String, String> {
        let mut tier = BTreeMap::new();
        for d in &f.computes {
            tier.insert(d.path.clone(), "compute".to_owned());
        }
        for d in &f.switches {
            tier.insert(d.path.clone(), d.tier.clone());
        }
        tier
    }
    pub fn violations(&self, f: &FabricDef) -> Vec<String> {
        let mut bad = Vec::new();
        if f.computes.len() != self.computes
            || f.computes
                .iter()
                .any(|d| d.ports.len() != self.compute_ports)
        {
            bad.push(format!(
                "computes are not {} with {} ports",
                self.computes, self.compute_ports
            ));
        }
        let tier = Self::tier_of(f);
        let mut switches = 0;
        let mut switch_ports = 0;
        let mut incidences = 0;
        for &(name, count, ports) in &self.tiers {
            let have: Vec<_> = f.switches.iter().filter(|d| d.tier == name).collect();
            if have.len() != count || have.iter().any(|d| d.ports.len() != ports) {
                bad.push(format!(
                    "tier {name} is not {count} switches of {ports} ports"
                ));
            }
            switches += count;
            switch_ports += count * ports;
            if name == "nvlink" {
                incidences += count * ports;
            }
        }
        if f.switches.len() != switches {
            bad.push(format!(
                "{} switches, expected {switches}",
                f.switches.len()
            ));
        }
        // Cable classes.
        let mut classes: BTreeMap<[String; 2], (usize, BTreeSet<u16>, BTreeSet<Option<u64>>)> =
            BTreeMap::new();
        // Per-device neighbour link counts.
        let mut neighbours: BTreeMap<(String, String), BTreeMap<String, usize>> = BTreeMap::new();
        for c in &f.connections {
            let (a, b) = (g::device_of(&c.src_path), g::device_of(&c.dst_path));
            let (Some(ta), Some(tb)) = (tier.get(a), tier.get(b)) else {
                bad.push(format!(
                    "cable {} - {} is not between devices",
                    c.src_path, c.dst_path
                ));
                continue;
            };
            let mut key = [ta.clone(), tb.clone()];
            key.sort();
            let entry = classes.entry(key).or_default();
            entry.0 += 1;
            entry.1.insert(c.positions);
            entry.2.insert(c.length_nm.map(|l| l.nm() / 1_000_000));
            for (x, y, ty) in [(a, b, tb), (b, a, ta)] {
                *neighbours
                    .entry((x.to_owned(), ty.clone()))
                    .or_default()
                    .entry(y.to_owned())
                    .or_default() += 1;
            }
        }
        let mut seen = BTreeSet::new();
        for &(a, b, cables, positions, length) in &self.classes {
            let mut key = [a.to_owned(), b.to_owned()];
            key.sort();
            seen.insert(key.clone());
            match classes.get(&key) {
                Some((n, lanes, lengths))
                    if *n == cables
                        && *lanes == BTreeSet::from([positions])
                        && *lengths == BTreeSet::from([Some(length)]) => {}
                other => bad.push(format!(
                    "cables between {a} and {b} are {other:?}, expected {cables} of {positions} lanes and {length} mm"
                )),
            }
        }
        for key in classes.keys() {
            if !seen.contains(key) {
                bad.push(format!(
                    "unexpected cables between {} and {}",
                    key[0], key[1]
                ));
            }
        }
        for &(from, to, degree, distinct, per) in &self.rules {
            for (device, t) in &tier {
                if t != from {
                    continue;
                }
                let links = neighbours.get(&(device.clone(), to.to_owned()));
                let total: usize = links.map_or(0, |m| m.values().sum());
                let count = links.map_or(0, |m| m.len());
                let uniform = links.map_or(false, |m| m.values().all(|&n| n == per));
                if total != degree || count != distinct || !uniform {
                    bad.push(format!(
                        "{device}: {total} links to {count} {to} devices, expected {degree} to {distinct} ({per} each)"
                    ));
                    break;
                }
            }
        }
        bad.extend(g::model_violations(f));
        // Graph cardinality: one vertex per port, one crossbar per switch, one vertex per NVLink
        // incidence; one edge per cable lane, per crossbar port and per NVLink incidence.
        let lanes: usize = self.classes.iter().map(|c| c.2 * usize::from(c.3)).sum();
        let vertices = self.computes * self.compute_ports + switch_ports + switches + incidences;
        let edges = lanes + switch_ports + incidences;
        match g::lower(f) {
            Err(error) => bad.push(format!("graph lowering: {error}")),
            Ok(lowered) => {
                if lowered.graph.num_vertices() != vertices as u64
                    || lowered.graph.num_edges() != edges as u64
                {
                    bad.push(format!(
                        "graph is {} vertices and {} edges, expected {vertices} and {edges}",
                        lowered.graph.num_vertices(),
                        lowered.graph.num_edges()
                    ));
                }
                bad.extend(g::plane_violations(
                    f,
                    &lowered.graph,
                    self.planes,
                    self.computes,
                ));
            }
        }
        bad.extend(g::graph_violations(f));
        bad
    }
}

// ---- The designs' own parameters ----

/// The three-tier Clos of `examples/designs/clos`: parameters from the design, wiring from
/// `libraries/topologies/clos.v`.
pub fn clos_spec() -> Clos {
    let p = design_parameters("examples/designs/clos");
    Clos {
        k: p["K"] as usize,
        pods: p["PODS"] as usize,
        switch_ports: 16,
        uplink_base: 8,
        local: Cable {
            length_mm: 2000,
            positions: 2,
        },
        fabric: Cable {
            length_mm: 8000,
            positions: 2,
        },
    }
}

/// The InfiniBand cluster `examples/designs/ib-cluster-256` from `libraries/devices/infiniband.v`:
/// two rails, 64-port switches, a leaf rack serving half a row's nodes per rail.
pub fn ib_spec() -> Tiered {
    let p = design_parameters("examples/designs/ib-cluster-256");
    let (rows, core_tier) = (p["ROWS"] as usize, p["CORE_TIER"] as usize);
    let (rails, ports, nodes_per_row, leaves_per_rail_row) = (2, 64, 64, 2);
    let down = ports / 2;
    let spines = rows * 64 / if core_tier == 1 { 32 } else { 64 };
    let cores = if core_tier == 1 { rows } else { 0 };
    let computes = rows * nodes_per_row;
    let mut tiers = vec![
        ("leaf", rows * rails * leaves_per_rail_row, ports),
        ("spine", rails * spines, ports),
    ];
    let mut classes = vec![
        // patch + trunk + patch, 1 m + 3 m + 1 m
        ("compute", "leaf", computes * rails, 8u16, 5000u64),
        ("leaf", "spine", rows * rails * 64, 8, 6000),
    ];
    let mut rules = vec![
        ("compute", "leaf", rails, rails, 1),
        ("leaf", "compute", down, down, 1),
        ("leaf", "spine", down, spines, down / spines),
        (
            "spine",
            "leaf",
            rows * leaves_per_rail_row * down / spines,
            rows * leaves_per_rail_row,
            down / spines,
        ),
    ];
    if cores > 0 {
        tiers.push(("core", rails * cores, ports));
        classes.push(("core", "spine", rails * spines * down, 8, 10000));
        rules.push(("spine", "core", down, cores, down / cores));
        rules.push(("core", "spine", spines * down / cores, spines, down / cores));
    }
    Tiered {
        computes,
        compute_ports: rails,
        tiers,
        classes,
        rules,
        planes: rails,
    }
}

/// The multi-plane source Clos `examples/designs/clos-source` from
/// `libraries/devices/clos_source.v`: two rows of eight racks of eight computers, four planes of
/// four leaf racks per row, eight spines and four cores per plane, an NVLink switch tray per eight
/// GPUs' worth of ports.
pub fn clos_source_spec() -> Tiered {
    let (rows, racks, nodes, planes, leaves_per_row, spines, cores) = (2, 8, 8, 4, 4, 8, 4);
    let computes = rows * racks * nodes;
    let leaf_up = 16;
    let leaf_count = rows * planes * leaves_per_row;
    let spine_up = 16;
    Tiered {
        computes,
        compute_ports: planes,
        tiers: vec![
            ("leaf", leaf_count, 32),
            ("spine", planes * spines, 32),
            ("core", planes * cores, 32),
            // eight 64-port NVLink switches per rack
            ("nvlink", rows * racks * 8, 64),
        ],
        classes: vec![
            // patch + trunk + patch, 1 m + 15 m + 1 m
            ("compute", "leaf", computes * planes, 12, 17000),
            ("leaf", "spine", leaf_count * leaf_up, 12, 27000),
            ("core", "spine", planes * spines * spine_up, 12, 22000),
        ],
        rules: vec![
            ("compute", "leaf", planes, planes, 1),
            (
                "leaf",
                "compute",
                computes / leaves_per_row / rows,
                computes / leaves_per_row / rows,
                1,
            ),
            ("leaf", "spine", leaf_up, spines, leaf_up / spines),
            (
                "spine",
                "leaf",
                rows * leaves_per_row * leaf_up / spines,
                rows * leaves_per_row,
                leaf_up / spines,
            ),
            ("spine", "core", spine_up, cores, spine_up / cores),
            (
                "core",
                "spine",
                spines * spine_up / cores,
                spines,
                spine_up / cores,
            ),
        ],
        planes,
    }
}

/// The configured AI training cluster of `examples/designs/onboarding-ai-training` from
/// `libraries/devices/onboarding_ai.v`: `GPU_BUDGET / 64` racks of eight computers (eight GPUs
/// each, four NICs) and one NVLink switch each, split over two halls in rows of `WIDTH` racks; per
/// plane one leaf per row, two spines and one core per hall.
pub fn complex_training_spec() -> Tiered {
    let budget =
        design_parameters("examples/designs/onboarding-ai-training")["GPU_BUDGET"] as usize;
    let racks = budget / 64;
    let (halls, planes, nodes, spine_per_hall, core_per_hall) = (2, 4, 8, 2, 1);
    let width = if racks % 2 == 0 && racks / 2 <= 2 {
        racks / 2
    } else {
        2
    };
    let rows: usize = (0..halls)
        .map(|h| (racks / 2 + usize::from(h < racks % 2)).div_ceil(width))
        .sum();
    let computes = racks * nodes;
    let leaves = planes * rows;
    let spines = planes * halls * spine_per_hall;
    let cores = planes * halls * core_per_hall;
    let leaf_down = width * nodes;
    let leaf_up = width * nodes;
    let spine_up = 32;
    let spines_per_plane = halls * spine_per_hall;
    let cores_per_plane = halls * core_per_hall;
    Tiered {
        computes,
        compute_ports: planes,
        tiers: vec![
            ("leaf", leaves, 64),
            ("spine", spines, 64),
            ("core", cores, 64),
            ("nvlink", racks, 64),
        ],
        classes: vec![
            // patch + trunk + patch, 2 m + 18 m + 2 m
            ("compute", "leaf", computes * planes, 8, 22000),
            ("leaf", "spine", leaves * leaf_up, 8, 75000),
            ("core", "spine", spines * spine_up, 8, 75000),
        ],
        rules: vec![
            ("compute", "leaf", planes, planes, 1),
            ("leaf", "compute", leaf_down, leaf_down, 1),
            (
                "leaf",
                "spine",
                leaf_up,
                spines_per_plane,
                leaf_up / spines_per_plane,
            ),
            (
                "spine",
                "leaf",
                rows * leaf_up / spines_per_plane,
                rows,
                leaf_up / spines_per_plane,
            ),
            (
                "spine",
                "core",
                spine_up,
                cores_per_plane,
                spine_up / cores_per_plane,
            ),
            (
                "core",
                "spine",
                spines_per_plane * spine_up / cores_per_plane,
                spines_per_plane,
                spine_up / cores_per_plane,
            ),
        ],
        planes,
    }
}

pub fn tiered_mutations() -> Vec<(&'static str, Box<dyn Fn(&mut FabricDef)>)> {
    let mut mutations = g::standard_mutations();
    // A cable between the wrong tiers: the far end of one cable moved to a computer's port is
    // caught by the cable classes; a short switch is caught by the tier populations.
    mutations.push((
        "a switch with too few ports",
        Box::new(|m: &mut FabricDef| {
            m.switches[0].ports.pop();
        }),
    ));
    mutations
}

/// The four-plane onboarding design `examples/designs/onboarding-four-planes` from
/// `libraries/devices/onboarding.v`: each row has two racks of four computers with one NIC per
/// plane; plane `p` has one leaf per row and one spine. Computer `c = 4 * rack + node` of row `r`
/// attaches NIC `p` to port `c` of leaf `(r, p)`; leaf `(r, p)` uplink `k` (port `16 + k`, `k < 8`)
/// goes to port `8 * r + k` of spine `p`.
pub fn four_planes(rows: usize) -> Expected {
    let (planes, racks, nodes, uplinks) = (4usize, 2usize, 4usize, 8usize);
    let compute = |r: usize, c: usize| {
        format!(
            "DC/HALL/rows[{r}]/row/racks[{}]/rack/nodes[{}]/node",
            c / nodes,
            c % nodes
        )
    };
    let leaf = |r: usize, p: usize| format!("DC/HALL/rows[{r}]/row/planes[{p}]/plane/rack/leaf");
    let spine = |p: usize| format!("DC/HALL/planes[{p}]/plane/row/rack/spine");
    let per_row = racks * nodes;
    let attach = Cable {
        length_mm: 3000,
        positions: 8,
    };
    let uplink = Cable {
        length_mm: 15000,
        positions: 8,
    };
    let mut links = BTreeMap::new();
    let mut computes = Vec::new();
    for r in 0..rows {
        for c in 0..per_row {
            computes.push(compute(r, c));
            for p in 0..planes {
                links.insert(
                    g::link(format!("{}/nic{p}", compute(r, c)), port(&leaf(r, p), c)),
                    attach,
                );
            }
        }
        for p in 0..planes {
            for k in 0..uplinks {
                links.insert(
                    g::link(port(&leaf(r, p), 16 + k), port(&spine(p), r * uplinks + k)),
                    uplink,
                );
            }
        }
    }
    let mut switches: Vec<String> = (0..planes).map(spine).collect();
    for r in 0..rows {
        for p in 0..planes {
            switches.push(leaf(r, p));
        }
    }
    // NIC ports of the same plane: 4 edges within a row (cable, crossbar walk, cable), 10 across
    // rows (leaf, spine and leaf walks and the two uplink cables); other planes are unreachable.
    let mut distances = Vec::new();
    for (ra, ca, pa) in iproduct3(rows, per_row, planes) {
        for (rb, cb, pb) in iproduct3(rows, per_row, planes) {
            if (ra, ca, pa) == (rb, cb, pb) {
                continue;
            }
            let want = if pa != pb {
                u32::MAX
            } else if ra == rb {
                4
            } else {
                10
            };
            distances.push((
                format!("{}/nic{pa}", compute(ra, ca)),
                format!("{}/nic{pb}", compute(rb, cb)),
                want,
            ));
        }
    }
    Expected {
        switches,
        switch_ports: 32,
        computes,
        compute_ports: planes,
        links,
        distances,
        incidences: 0,
    }
}

fn iproduct3(a: usize, b: usize, c: usize) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for x in 0..a {
        for y in 0..b {
            for z in 0..c {
                out.push((x, y, z));
            }
        }
    }
    out
}
