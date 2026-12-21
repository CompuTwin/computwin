#![cfg(feature = "verilog")]
//! The showcase grouped-fabric machines are verified by analysis, not by comparison with a saved
//! expansion (RT-ARCH-809).
//!
//! Two library families build them: the grouped dragonflies (LUMI, Alps, Frontier, El Capitan,
//! Aurora: `rt_sdf_*`) and the folded Clos machines (CM-5, Summit, Colossus: `rt_scl_*`). For each
//! the expected wiring is written below as formulas of the design's own parameters (group, router,
//! rack, plane and hall counts, links per pair, uplinks), independently of the HDL tables:
//! the dragonfly local mesh, the global links `((g+p)*L+l) % routers` with ports filled in
//! ascending peer order, endpoint `e` to router `e % routers`; the Clos leaf of entry `i`
//! (`i % leaves`, port `i / leaves`), leaf uplink `u` of source `s` to spine `(s+u) % spines`,
//! spine uplink `j` of spine `d` to core `(d+j) % cores`. The product's own analyses then check
//! the built model: cable chains through the patch panels (`chain_analysis`), segment lengths,
//! `validate_materialized`, the required reachability domains, and the graph's shortest-path
//! distances between computer NICs against hop distances of a formula graph.
//! `mutations_are_rejected` shows that wrong designs fail; it runs on the shipped CM-5 and on
//! small variants of the other machines built from the same library modules.
use fabric_model::FabricDef;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::{fs, path::PathBuf, time::Instant};

include!("support/topology_analysis.rs");
use topo::*;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

include!("support/wired_design.rs");

// ---------------------------------------------------------------------------------------------
// Grouped dragonflies.

#[derive(Clone, Copy, Debug)]
struct Df {
    groups: usize,
    routers: usize,
    links: usize,
    computers: usize,
    per_rack: usize,
    nics: usize,
    ports: usize,
    local_mm: u64,
    global_mm: u64,
    patch_mm: u64,
    trunk_mm: u64,
    drop_mm: u64,
}

impl Df {
    fn group_nodes(&self, g: usize) -> usize {
        self.computers / self.groups + usize::from(g < self.computers % self.groups)
    }
    fn router(&self, g: usize, r: usize) -> String {
        format!("DC/HALL/groups[{g}]/group/switches[{r}]/rack/group")
    }
    fn node(&self, g: usize, k: usize) -> String {
        format!(
            "DC/HALL/groups[{g}]/group/racks[{}]/rack/nodes[{}]/node",
            k / self.per_rack,
            k % self.per_rack
        )
    }
    /// The peers whose pair link lands on router `rho` of group `g`, ascending.
    fn peers(&self, g: usize, rho: usize) -> Vec<usize> {
        (0..self.groups)
            .filter(|p| *p != g)
            .filter(|p| (0..self.links).any(|l| ((g + p) * self.links + l) % self.routers == rho))
            .collect()
    }
    fn global_window(&self) -> usize {
        (0..self.groups)
            .flat_map(|g| (0..self.routers).map(move |r| (g, r)))
            .map(|(g, r)| self.peers(g, r).len())
            .max()
            .unwrap()
    }
    fn expected(&self) -> Expected {
        let routers = self.routers;
        let endpoint_port = routers - 1 + self.global_window();
        let mut direct = Vec::new();
        for g in 0..self.groups {
            // Local mesh: router s port d-1 to router d port s.
            for s in 0..routers {
                for d in s + 1..routers {
                    direct.push(Cable {
                        key: format!("{}/p{}", self.router(g, s), d - 1),
                        end: End::Port(format!("{}/p{s}", self.router(g, d))),
                        mm: self.local_mm,
                    });
                }
            }
        }
        for s in 0..self.groups {
            for d in s + 1..self.groups {
                for l in 0..self.links {
                    let rho = ((s + d) * self.links + l) % routers;
                    let port = |g: usize, peer: usize| {
                        let index = self.peers(g, rho).iter().position(|p| *p == peer).unwrap();
                        format!("{}/p{}", self.router(g, rho), routers - 1 + index)
                    };
                    direct.push(Cable {
                        key: port(s, d),
                        end: End::Port(port(d, s)),
                        mm: self.global_mm,
                    });
                }
            }
        }
        let (mut endpoints, mut domain) = (Vec::new(), BTreeSet::new());
        let per_rack_entries = self.per_rack * self.nics;
        for g in 0..self.groups {
            for k in 0..self.group_nodes(g) {
                for j in 0..self.nics {
                    let entry = k * self.nics + j;
                    let router = entry % routers;
                    let nic = format!("{}/nic{j}", self.node(g, k));
                    domain.insert(nic.clone());
                    // The router's attachments (entries router + a*routers) take its panel slots
                    // in the authored rack-identity order, decimal text, then attachment number.
                    let attachments = (self.group_nodes(g) * self.nics)
                        .saturating_sub(router)
                        .div_ceil(routers);
                    let rack_of =
                        |a: usize| ((router + a * routers) / per_rack_entries).to_string();
                    let a = entry / routers;
                    let slot = (0..attachments)
                        .filter(|b| (rack_of(*b), *b) < (rack_of(a), a))
                        .count();
                    endpoints.push(Endpoint {
                        nic,
                        to: End::Port(format!(
                            "{}/p{}",
                            self.router(g, router),
                            endpoint_port + entry / routers
                        )),
                        segments: [self.patch_mm, self.trunk_mm, self.drop_mm],
                        compute_face: Some((
                            format!(
                                "DC/HALL/groups[{g}]/group/racks[{}]/rack/panel",
                                k / self.per_rack
                            ),
                            (k % self.per_rack) * self.nics + j,
                        )),
                        switch_face: Some((
                            format!("DC/HALL/groups[{g}]/group/switches[{router}]/rack/panel"),
                            slot,
                        )),
                    });
                }
            }
        }
        let compute_racks: usize = (0..self.groups)
            .map(|g| self.group_nodes(g).div_ceil(self.per_rack))
            .sum();
        let sample_nodes: BTreeSet<(usize, usize)> = (0..self.groups)
            .step_by((self.groups / 6).max(1))
            .map(|g| (g, 0))
            .chain([
                (self.groups - 1, self.group_nodes(self.groups - 1) - 1),
                (0, self.group_nodes(0) / 2),
            ])
            .collect();
        Expected {
            direct,
            endpoints,
            computes: self.computers,
            switches: self.groups * routers,
            racks: compute_racks + self.groups * routers,
            panels: compute_racks + self.groups * routers,
            radix: vec![("endpoint", self.ports)],
            transceivers: true,
            domains: vec![domain],
            sample: sample_nodes
                .into_iter()
                .map(|(g, k)| format!("{}/nic0", self.node(g, k)))
                .collect(),
        }
    }
}

const LUMI: Df = Df {
    groups: 24,
    routers: 32,
    links: 4,
    computers: 2978,
    per_rack: 8,
    nics: 4,
    ports: 64,
    local_mm: 2000,
    global_mm: 10000,
    patch_mm: 1000,
    trunk_mm: 3000,
    drop_mm: 1000,
};
const ALPS: Df = Df {
    computers: 2688,
    ..LUMI
};
const FRONTIER: Df = Df {
    groups: 74,
    computers: 9408,
    ..LUMI
};
const EL_CAPITAN: Df = Df {
    groups: 88,
    computers: 11136,
    ..LUMI
};
const AURORA: Df = Df {
    groups: 128,
    links: 2,
    computers: 10624,
    nics: 8,
    ..LUMI
};

// ---------------------------------------------------------------------------------------------
// Folded Clos machines.

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Cm5,
    Summit,
    Colossus,
}

#[derive(Clone, Copy, Debug)]
struct Clos {
    kind: Kind,
    halls: usize,
    long_halls: usize,
    rows: usize,
    racks: usize,
    long_last: usize,
    short_last: usize,
    nodes: usize,
    planes: usize,
    /// Leaves per row and plane (Colossus derives them from the rack and node counts).
    leaves: usize,
    spines: usize,
    cores: usize,
    ports: usize,
    /// Leaf ports facing computers; the uplinks follow.
    leaf_down: usize,
    uplinks: usize,
    spine_down: usize,
    patch_mm: u64,
    trunk_mm: u64,
    drop_mm: u64,
    spine_mm: u64,
    core_mm: u64,
}

impl Clos {
    fn last_racks(&self, h: usize) -> usize {
        if self.kind == Kind::Colossus && h >= self.long_halls {
            self.short_last
        } else if self.kind == Kind::Colossus {
            self.long_last
        } else {
            self.racks
        }
    }
    fn row_racks(&self, h: usize, r: usize) -> usize {
        if r == self.rows - 1 {
            self.last_racks(h)
        } else {
            self.racks
        }
    }
    fn row_leaves(&self, h: usize, r: usize) -> usize {
        if self.kind == Kind::Colossus {
            (self.row_racks(h, r) * self.nodes).div_ceil(self.leaf_down)
        } else {
            self.leaves
        }
    }
    fn hall_leaves(&self) -> usize {
        (self.rows - 1) * self.row_leaves(0, 0) + self.row_leaves(0, self.rows - 1)
    }
    fn row(&self, h: usize, r: usize) -> String {
        match self.kind {
            Kind::Colossus => format!("DC/halls[{h}]/hall/rows[{r}]/row"),
            _ => format!("DC/HALL/rows[{r}]/row"),
        }
    }
    fn host(&self, h: usize, r: usize, k: usize, n: usize) -> String {
        format!("{}/racks[{k}]/rack/nodes[{n}]/node", self.row(h, r))
    }
    fn leaf(&self, h: usize, r: usize, p: usize, l: usize) -> String {
        match self.kind {
            Kind::Cm5 => format!("{}/leaf_racks[{l}]/rack/leaf", self.row(h, r)),
            _ => format!(
                "{}/planes[{p}]/plane/leaf_racks[{l}]/rack/leaf",
                self.row(h, r)
            ),
        }
    }
    fn plane(&self, h: usize, p: usize) -> String {
        match self.kind {
            Kind::Cm5 => "DC/HALL".into(),
            Kind::Summit => format!("DC/HALL/planes[{p}]/plane"),
            Kind::Colossus => format!("DC/halls[{h}]/hall/planes[{p}]/plane"),
        }
    }
    /// Spine `d` of plane `p`; across halls the spines are numbered hall-major.
    fn spine(&self, p: usize, d: usize) -> String {
        format!(
            "{}/spine_row/racks[{}]/rack/spine",
            self.plane(d / self.spines, p),
            d % self.spines
        )
    }
    fn core(&self, p: usize, c: usize) -> String {
        format!(
            "{}/core_row/racks[{}]/rack/core",
            self.plane(c / self.cores, p),
            c % self.cores
        )
    }
    fn expected(&self) -> Expected {
        let planes = self.planes;
        let (destinations, cores) = (self.halls * self.spines, self.halls * self.cores);
        let spine_up = self.ports - self.spine_down;
        let (mut direct, mut endpoints) = (Vec::new(), Vec::new());
        let leaf_ports = arrival_ports(self.halls * self.hall_leaves(), self.uplinks, destinations);
        let core_ports = arrival_ports(destinations, spine_up, cores.max(1));
        let mut domains: Vec<BTreeSet<String>> = vec![BTreeSet::new(); planes];
        let (mut computes, mut leaves, mut compute_racks) = (0, 0, 0);
        let mut hosts = Vec::new();
        for h in 0..self.halls {
            for r in 0..self.rows {
                let (racks, row_leaves) = (self.row_racks(h, r), self.row_leaves(h, r));
                compute_racks += racks;
                leaves += planes * row_leaves;
                computes += racks * self.nodes;
                for k in 0..racks {
                    for n in 0..self.nodes {
                        // Entry `i` of a row's plane hangs on leaf `i % leaves`, port `i / leaves`.
                        let entry = k * self.nodes + n;
                        for p in 0..planes {
                            let nic = format!("{}/nic{p}", self.host(h, r, k, n));
                            domains[p].insert(nic.clone());
                            endpoints.push(Endpoint {
                                nic,
                                to: End::Port(format!(
                                    "{}/p{}",
                                    self.leaf(h, r, p, entry % row_leaves),
                                    entry / row_leaves
                                )),
                                segments: [self.patch_mm, self.trunk_mm, self.drop_mm],
                                compute_face: None,
                                switch_face: None,
                            });
                        }
                    }
                }
                for l in 0..row_leaves {
                    // Source index of the leaf within its plane, hall-major.
                    let s = h * self.hall_leaves() + r * self.row_leaves(h, 0) + l;
                    for p in 0..planes {
                        for u in 0..self.uplinks {
                            direct.push(Cable {
                                key: format!("{}/p{}", self.leaf(h, r, p, l), self.leaf_down + u),
                                end: End::Port(format!(
                                    "{}/p{}",
                                    self.spine(p, (s + u) % destinations),
                                    leaf_ports[s][u]
                                )),
                                mm: self.spine_mm,
                            });
                        }
                    }
                }
            }
        }
        if self.cores > 0 {
            for p in 0..planes {
                for d in 0..destinations {
                    for j in 0..spine_up {
                        direct.push(Cable {
                            key: format!("{}/p{}", self.spine(p, d), self.spine_down + j),
                            end: End::Port(format!(
                                "{}/p{}",
                                self.core(p, (d + j) % cores),
                                core_ports[d][j]
                            )),
                            mm: self.core_mm,
                        });
                    }
                }
            }
        }
        let spines = planes * destinations;
        let core_count = planes * cores;
        // Sampled computers: first and last node of every hall's first and last row.
        for h in [0, self.halls - 1] {
            for r in [0, self.rows - 1] {
                for (k, n) in [(0, 0), (self.row_racks(h, r) - 1, self.nodes - 1)] {
                    hosts.push(format!("{}/nic0", self.host(h, r, k, n)));
                }
            }
        }
        hosts.sort();
        hosts.dedup();
        Expected {
            direct,
            endpoints,
            computes,
            switches: leaves + spines + core_count,
            racks: compute_racks + leaves + spines + core_count,
            panels: compute_racks + leaves,
            radix: vec![
                ("leaf", self.ports),
                ("spine", self.ports),
                ("core", self.ports),
            ],
            transceivers: true,
            domains,
            sample: hosts,
        }
    }
}

const CM5: Clos = Clos {
    kind: Kind::Cm5,
    halls: 1,
    long_halls: 1,
    rows: 16,
    racks: 8,
    long_last: 8,
    short_last: 8,
    nodes: 8,
    planes: 1,
    leaves: 2,
    spines: 16,
    cores: 0,
    ports: 64,
    leaf_down: 32,
    uplinks: 32,
    spine_down: 64,
    patch_mm: 1000,
    trunk_mm: 3000,
    drop_mm: 1000,
    spine_mm: 6000,
    core_mm: 0,
};
const SUMMIT: Clos = Clos {
    kind: Kind::Summit,
    halls: 1,
    long_halls: 1,
    rows: 24,
    racks: 24,
    long_last: 24,
    short_last: 24,
    nodes: 8,
    planes: 2,
    leaves: 11,
    spines: 264,
    cores: 132,
    ports: 36,
    leaf_down: 18,
    uplinks: 18,
    spine_down: 18,
    patch_mm: 1000,
    trunk_mm: 3000,
    drop_mm: 1000,
    spine_mm: 6000,
    core_mm: 10000,
};
const COLOSSUS: Clos = Clos {
    kind: Kind::Colossus,
    halls: 17,
    long_halls: 14,
    rows: 8,
    racks: 24,
    long_last: 16,
    short_last: 15,
    nodes: 8,
    planes: 8,
    leaves: 6,
    spines: 46,
    cores: 23,
    ports: 64,
    leaf_down: 32,
    uplinks: 32,
    spine_down: 32,
    patch_mm: 1000,
    trunk_mm: 3000,
    drop_mm: 1000,
    spine_mm: 6000,
    core_mm: 10000,
};

// ---------------------------------------------------------------------------------------------
// Checking a built design and the mutation controls.

fn timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let value = f();
    eprintln!("{label}: {:.1}s", start.elapsed().as_secs_f64());
    value
}

/// Deliberately wrong designs: each must be flagged by the analyses.
fn mutations_are_rejected(
    good: &FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    e: &Expected,
    wrong_arity: &Expected,
) {
    assert_eq!(analyses(good, view, e), Vec::<String>::new());
    let nic = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/nic") || c.dst_path.contains("/nic")
    };
    let endpoint = good.connections.iter().position(|c| nic(c)).unwrap();
    let directs: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| !nic(c))
        .map(|(i, _)| i)
        .collect();
    // A removed endpoint chain and removed links at the start, middle and end of the direct cables
    // (the direct cables are ordered by tier, so these cover every tier).
    let removed = [
        endpoint,
        directs[0],
        directs[directs.len() / 2],
        directs[directs.len() - 1],
    ];
    for index in removed {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !structure_violations(&broken, view, e).is_empty(),
            "removed link {index} must reject"
        );
    }
    // The graph analysis alone sees a removed link when every sampled pair is affected.
    let mut cut = good.clone();
    cut.connections.remove(endpoint);
    assert!(
        !graph_violations(&cut, e).is_empty(),
        "graph analysis must see a cut endpoint chain"
    );
    // Miswired pairs: two direct links of the same tier trade destination ports; two endpoints
    // trade computer ports.
    for (a, b) in [
        (directs[0], directs[directs.len() / 3]),
        (directs[directs.len() / 2], directs[directs.len() - 1]),
    ] {
        let mut swapped = good.clone();
        let (da, db) = (
            swapped.connections[a].dst_path.clone(),
            swapped.connections[b].dst_path.clone(),
        );
        if da == db {
            continue;
        }
        swapped.connections[a].dst_path = db;
        swapped.connections[b].dst_path = da;
        assert!(
            !structure_violations(&swapped, view, e).is_empty(),
            "swapped endpoints must reject"
        );
    }
    let second = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| nic(c))
        .map(|(i, _)| i)
        .nth(5)
        .unwrap();
    let mut crossed = good.clone();
    let (sa, sb) = (
        crossed.connections[endpoint].src_path.clone(),
        crossed.connections[second].src_path.clone(),
    );
    assert_ne!(sa, sb);
    crossed.connections[endpoint].src_path = sb;
    crossed.connections[second].src_path = sa;
    assert!(
        !structure_violations(&crossed, view, e).is_empty(),
        "crossed endpoints must reject"
    );
    // Two cables landing on one device trade ports: the device-level wiring is unchanged but the
    // port assignment is wrong.
    {
        let mut by_device: HashMap<String, Vec<usize>> = HashMap::new();
        for &i in &directs {
            by_device
                .entry(device(&good.connections[i].dst_path).to_owned())
                .or_default()
                .push(i);
        }
        let pair = by_device
            .values()
            .find(|v| v.len() >= 2)
            .expect("a device with two cables");
        let (a, b) = (pair[0], pair[1]);
        let mut traded = good.clone();
        let (pa, pb) = (
            traded.connections[a].dst_path.clone(),
            traded.connections[b].dst_path.clone(),
        );
        assert_ne!(pa, pb);
        traded.connections[a].dst_path = pb;
        traded.connections[b].dst_path = pa;
        assert!(
            !structure_violations(&traded, view, e).is_empty(),
            "traded device ports must reject"
        );
    }
    // A broken chain: one segment missing from an endpoint connection.
    let mut chain = good.clone();
    chain.connections[endpoint].segment_cable_ids.pop();
    assert!(
        !structure_violations(&chain, view, e).is_empty(),
        "broken cable chain must reject"
    );
    // Wrong arity: the same design against another shape; a switch short of a port.
    assert!(
        !structure_violations(good, view, wrong_arity).is_empty(),
        "wrong arity must reject"
    );
    let mut short = good.clone();
    short.switches[0].ports.pop();
    assert!(
        !structure_violations(&short, view, e).is_empty(),
        "short switch must reject"
    );
    // A wrong role, a wrong cable length and a domain that lost a NIC.
    let mut role = good.clone();
    role.computes[0].ports[0].direction = fabric_model::PortDirection::Fabric;
    assert!(
        !structure_violations(&role, view, e).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    length.connections[directs[0]].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !structure_violations(&length, view, e).is_empty(),
        "length mutation must reject"
    );
    let mut domain = good.clone();
    domain
        .required_reachability_domains
        .values_mut()
        .next()
        .unwrap()
        .pop();
    assert!(
        !structure_violations(&domain, view, e).is_empty(),
        "short domain must reject"
    );
}

fn check(name: &str, project: &std::path::Path, e: &Expected, mutate: Option<Expected>) {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    let archive = tempfile::tempdir().unwrap();
    let built = timed(&format!("{name} native build_archive"), || {
        physical::build_archive(project, archive.path(), Default::default(), false)
            .unwrap_or_else(|err| panic!("{name} native project must compile: {err:#}"))
    });
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    assert!(
        tables
            .component_bindings
            .values()
            .flat_map(|b| b["modes"].as_object().unwrap().values())
            .all(|m| m.get("lanes").is_none_or(Value::is_null)),
        "{name}: configured hardware retains unknown electrical lane counts"
    );
    let fabric = timed(&format!("{name} expand fabric"), || {
        stored.fabric().unwrap()
    });
    let f = &fabric;
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let violations = timed(&format!("{name} analyses"), || analyses(f, &view, e));
    assert!(
        violations.is_empty(),
        "{name}: {:#?}",
        &violations[..violations.len().min(10)]
    );
    // Native panels carry their full ordered faces.
    for panel in &view.panels {
        assert_eq!(panel.ports_front.len(), panel.ports_back.len());
    }
    assert!(f.device_geometry.is_empty());
    assert!(f
        .computes
        .iter()
        .all(|d| d.part.is_none() && d.position_3d.is_none()));
    assert!(f
        .switches
        .iter()
        .all(|d| d.part.is_none() && d.position_3d.is_none()));
    assert!(f.racks.iter().all(|r| r.part.is_none()));
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{name}: {failures:#?}");
    if let Some(wrong) = mutate {
        mutations_are_rejected(f, &view, e, &wrong);
    }
    drop(view);
    drop(fabric);
    drop(stored);
    drop(db);
    timed(&format!("{name} persistence"), || {
        let sqlite_bytes = fs::read(archive.path().join(MODEL_FILE)).unwrap();
        let replay = tempfile::tempdir().unwrap();
        let rebuilt =
            physical::rebuild_matching(project, replay.path(), Default::default(), &built.seal)
                .unwrap();
        assert_eq!(rebuilt, built.seal);
        let replay_bytes = fs::read(replay.path().join(MODEL_FILE)).unwrap();
        assert!(
            replay_bytes == sqlite_bytes,
            "{name}: the persisted model.sqlite changed on rebuild"
        );
    });
}

fn shipped_df(name: &str, project: &str, df: &Df) {
    let path = root().join(project);
    assert!(
        path.join("design.json").is_file(),
        "{name}: native project {project} is absent"
    );
    check(name, &path.join("design.v"), &df.expected(), None);
}

fn shipped_clos(name: &str, project: &str, clos: &Clos, mutate: bool) {
    let path = root().join(project);
    assert!(
        path.join("design.json").is_file(),
        "{name}: native project {project} is absent"
    );
    let wrong = mutate.then(|| {
        Clos {
            uplinks: clos.uplinks - 1,
            ..*clos
        }
        .expected()
    });
    check(name, &path.join("design.v"), &clos.expected(), wrong);
}

fn edit_sets(text: &str, sets: &[(&str, usize)]) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let mut line = line.to_owned();
        for (name, value) in sets {
            if line.starts_with(&format!("set {name} ")) {
                line = format!("set {name} {value}");
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// A shipped project with its top module and the dimensions its constraints hard-code replaced.
fn variant(project: &str, design: &str, sets: &[(&str, usize)]) -> tempfile::TempDir {
    let fixture = copied_with(project, |m| {
        m.as_object_mut().unwrap().remove("parameters");
    });
    fs::write(fixture.path().join("design.v"), design).unwrap();
    let constraints = fixture.path().join("constraints.tcl");
    fs::write(
        &constraints,
        edit_sets(&fs::read_to_string(&constraints).unwrap(), sets),
    )
    .unwrap();
    fixture
}

fn df_design(d: &Df) -> String {
    format!(
        "module design; rt_sdf_datacenter #(.SYSTEM(4),.GROUPS({}),.SWITCHES({}),.LINKS_PER_PAIR({}),\
         .COMPUTERS({}),.NODES_PER_RACK({}),.NICS({}),.COMPUTE_PANEL(32),.PORTS({}),.SWITCH_PANEL(64),\
         .LOCAL_MM({}),.GLOBAL_MM({}),.PATCH_MM({}),.TRUNK_MM({}),.DROP_MM({})) DC(); endmodule\n",
        d.groups, d.routers, d.links, d.computers, d.per_rack, d.nics, d.ports, d.local_mm,
        d.global_mm, d.patch_mm, d.trunk_mm, d.drop_mm
    )
}

#[test]
fn lumi_full_original_matches_native_project() {
    shipped_df("lumi", "examples/designs/showcase-lumi", &LUMI);
}

#[test]
fn cm5_full_original_matches_native_project() {
    shipped_clos("cm-5", "examples/designs/showcase-cm-5", &CM5, true);
}

#[test]
fn summit_full_original_matches_native_project() {
    shipped_clos("summit", "examples/designs/showcase-summit", &SUMMIT, false);
}

#[test]
#[ignore = "large: full-original Colossus (1,000,384 cables, 1,145,868 elaborated instances); run explicitly in release"]
fn colossus_full_original_matches_native_project() {
    shipped_clos(
        "colossus",
        "examples/designs/showcase-colossus",
        &COLOSSUS,
        false,
    );
}

#[test]
fn alps_full_original_matches_native_project() {
    shipped_df("alps", "examples/designs/showcase-alps", &ALPS);
}

#[test]
fn frontier_full_original_matches_native_project() {
    shipped_df("frontier", "examples/designs/showcase-frontier", &FRONTIER);
}

#[test]
fn el_capitan_full_original_matches_native_project() {
    shipped_df(
        "el-capitan",
        "examples/designs/showcase-el-capitan",
        &EL_CAPITAN,
    );
}

#[test]
fn aurora_full_original_matches_native_project() {
    shipped_df("aurora", "examples/designs/showcase-aurora", &AURORA);
}

/// The same library modules at small dimensions: built, verified and shown to reject wrong designs.
#[test]
fn small_dragonflies_satisfy_the_formulas_and_reject_wrong_designs() {
    for small in [
        Df {
            groups: 5,
            routers: 8,
            links: 2,
            computers: 21,
            ..LUMI
        },
        Df {
            groups: 4,
            routers: 8,
            links: 1,
            computers: 50,
            ..LUMI
        },
    ] {
        let fixture = variant(
            "examples/designs/showcase-lumi",
            &df_design(&small),
            &[
                ("groups", small.groups),
                ("computers", small.computers),
                ("switches", small.routers),
            ],
        );
        let wrong = Df {
            links: small.links + 1,
            ..small
        };
        check(
            &format!("dragonfly {small:?}"),
            &fixture.path().join("design.v"),
            &small.expected(),
            Some(wrong.expected()),
        );
    }
}

#[test]
fn small_clos_machines_satisfy_the_formulas_and_reject_wrong_designs() {
    let summit = Clos {
        rows: 3,
        racks: 4,
        long_last: 4,
        short_last: 4,
        leaves: 2,
        spines: 6,
        cores: 3,
        ..SUMMIT
    };
    let colossus = Clos {
        halls: 3,
        long_halls: 2,
        rows: 2,
        racks: 4,
        long_last: 3,
        short_last: 2,
        spines: 4,
        cores: 2,
        ..COLOSSUS
    };
    let cases = [
        (
            "examples/designs/showcase-summit",
            "module design; rt_scl_planar_datacenter #(.SYSTEM(1),.ROWS(3),.RACKS(4),.NODES(8),.PLANES(2),.COMPUTE_PANEL(16),.LEAVES(2),.SPINES(6),.CORES(3),.PORTS(36),.LEAF_PANEL(18),.UPLINK_PORT(18),.UPLINKS(18),.SPINE_UPLINK_PORT(18),.PATCH_MM(1000),.TRUNK_MM(3000),.DROP_MM(1000),.SPINE_MM(6000),.CORE_MM(10000)) DC(); endmodule\n",
            vec![("rows", 3), ("racks", 4), ("leaves", 2), ("spines", 6), ("cores", 3)],
            summit,
        ),
        (
            "examples/designs/showcase-colossus",
            "module design; rt_scl_multihall_datacenter #(.SYSTEM(2),.HALLS(3),.LONG_HALLS(2),.ROWS(2),.RACKS(4),.LONG_LAST(3),.SHORT_LAST(2),.NODES(8),.PLANES(8),.COMPUTE_PANEL(64),.SPINES(4),.CORES(2),.PORTS(64),.LEAF_PANEL(32),.UPLINK_PORT(32),.UPLINKS(32),.SPINE_UPLINK_PORT(32),.PATCH_MM(1000),.TRUNK_MM(3000),.DROP_MM(1000),.SPINE_MM(6000),.CORE_MM(10000)) DC(); endmodule\n",
            // The Colossus constraints are authored per module and read the dimensions from the
            // design's own blocks: the design text above is the only place they are set.
            vec![],
            colossus,
        ),
    ];
    for (project, design, sets, clos) in cases {
        let fixture = variant(project, design, &sets);
        let wrong = Clos {
            uplinks: clos.uplinks - 1,
            ..clos
        };
        check(
            &format!("{clos:?}"),
            &fixture.path().join("design.v"),
            &clos.expected(),
            Some(wrong.expected()),
        );
        if clos.kind == Kind::Colossus {
            leaf_racks_follow_the_full_row_width(&fixture.path().join("design.v"), &clos);
        }
    }
}

/// The leaf racks of every row sit after the FULL row width, by formula. The script states no
/// number for it: the hall takes it from its rows (the most racks of any row), so a variant with
/// `.RACKS(4)` puts leaf plane `p` of a row at `(RACKS + p x leaves + l) x 600` mm, also in the
/// shorter last row of a hall (3 or 2 racks), and a script that kept 24 would place them at 24.
/// Hall `h` stands at x = (h mod 5) x 60 m, z = (h div 5) x 45 m (the original's authored intent,
/// stated by no part of the design), row `r` at z = r x 2400 mm.
fn leaf_racks_follow_the_full_row_width(design: &std::path::Path, clos: &Clos) {
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        design,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let position = |id: &str| {
        let rack = fabric
            .racks
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("no rack {id}"));
        let p = rack
            .position_3d
            .unwrap_or_else(|| panic!("rack {id} has no position"));
        [p.x, p.y, p.z]
    };
    let mut checked = 0;
    for h in 0..clos.halls {
        for r in 0..clos.rows {
            let leaves = clos.row_leaves(h, r);
            for p in 0..clos.planes {
                for l in 0..leaves {
                    let id = clos
                        .leaf(h, r, p, l)
                        .strip_suffix("/leaf")
                        .unwrap()
                        .to_owned();
                    let x = ((h % 5) * 60_000 + (clos.racks + p * leaves + l) * 600) as f64;
                    let z = ((h / 5) * 45_000 + r * 2400) as f64;
                    assert_eq!(position(&id), [x / 1000.0, 0.0, z / 1000.0], "{id}");
                    checked += 1;
                }
            }
        }
    }
    let expected: usize = (0..clos.halls)
        .map(|h| {
            (0..clos.rows)
                .map(|r| clos.planes * clos.row_leaves(h, r))
                .sum::<usize>()
        })
        .sum();
    assert_eq!(checked, expected);
    assert!(checked > 0);
}

/// Copy a showcase project to a temporary directory with flat library copies
/// and override one parameter. Used for capacity rejection controls.
fn copied(project: &str, parameter: &str, value: u64) -> tempfile::TempDir {
    copied_with(project, |manifest| {
        manifest["parameters"][parameter] = json!(value);
    })
}

/// Copy a showcase project with flat library copies and edit its manifest.
fn copied_with(project: &str, edit: impl FnOnce(&mut Value)) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let source = root().join(project);
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    for key in ["sources", "specifications", "constraints"] {
        for input in manifest[key].as_array_mut().unwrap() {
            let file = source.join(input.as_str().unwrap()).canonicalize().unwrap();
            let name = file.file_name().unwrap();
            fs::copy(&file, tmp.path().join(name)).unwrap();
            *input = json!(name.to_str().unwrap());
        }
    }
    let mut dirs = Vec::new();
    for (index, dir) in manifest["library_dirs"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let from = source.join(dir.as_str().unwrap());
        let to = tmp.path().join(format!("lib{index}"));
        fs::create_dir(&to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
            }
        }
        dirs.push(json!(format!("lib{index}")));
    }
    manifest["library_dirs"] = json!(dirs);
    edit(&mut manifest);
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}

#[test]
fn dragonfly_populations_outside_configured_capacity_reject() {
    // Fewer computers than groups, then one computer beyond the endpoint
    // ports every LUMI router has after its local and global windows.
    for (computers, marker) in [
        (23, "rt_error_showcase_dragonfly_hall_dimensions"),
        (5761, "rt_error_showcase_dragonfly_switch_endpoint_capacity"),
    ] {
        let fixture = copied("examples/designs/showcase-lumi", "COMPUTERS", computers);
        let out = tempfile::tempdir().unwrap();
        let error = fabric_engine::model_store::physical::build_archive(
            &fixture.path().join("design.v"),
            out.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("population outside configured capacity must reject");
        assert!(format!("{error:#}").contains(marker), "{error:#}");
    }
}

#[test]
fn lumi_original_partial_rack_overlap_rejects_natively() {
    use fabric_engine::{
        verilog_constraints::ConstraintRejection, verilog_resolution::ResolutionFailure,
    };

    let fixture = copied(
        "examples/designs/showcase-lumi",
        "COMPUTERS",
        LUMI.computers as u64,
    );
    let constraints = fixture.path().join("constraints.tcl");
    let text = fs::read_to_string(&constraints).unwrap();
    // The original stacks a partial rack upward until its last 2U computer
    // starts at U40. Full racks use the stock top-down placement.
    let native = "set_property RT_RACK_U [expr {41-2*($n+1)}]";
    assert_eq!(text.matches(native).count(), 1);
    let text = text.replace(
        native,
        "set_property RT_RACK_U [expr {$nodes == 8 ? 41-2*($n+1) : 42-2*($nodes-$n)}]",
    );
    fs::write(&constraints, text).unwrap();
    let out = tempfile::tempdir().unwrap();
    let error = fabric_engine::model_store::physical::build_archive(
        &fixture.path().join("design.v"),
        out.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("the original overlapping placement must reject");
    let failure = if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
        &rejected.0
    } else {
        let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        else {
            panic!("{error:#}");
        };
        let [candidate] = candidates.as_slice() else {
            panic!("{error:#}");
        };
        candidate
            .constraint_failure
            .as_ref()
            .expect("the rack overlap is a typed failure")
    };
    failure.validate().unwrap();
    let [diagnostic] = failure.diagnostics.as_slice() else {
        panic!("{failure:#?}");
    };

    // Derive the first partial rack from the original population and the rack
    // width, independently of the authored Tcl and the lowered placement rows.
    let last = LUMI.group_nodes(0) - 1;
    let rack = format!(
        "DC/HALL/groups[0]/group/racks[{}]/rack",
        last / LUMI.per_rack
    );
    let node = LUMI.node(0, last);
    let panel = format!("{rack}/panel");
    let context = diagnostic
        .rack_placement
        .as_ref()
        .expect("missing physical rack witness");
    assert_eq!(context.rack.as_ref().unwrap().path, rack);
    assert_eq!(
        context
            .devices
            .iter()
            .map(|device| (device.path.as_str(), device.start_u, device.height_u))
            .collect::<Vec<_>>(),
        [
            (node.as_str(), Some(40), Some(2)),
            (panel.as_str(), Some(41), Some(2))
        ],
    );
    for witness in [
        format!("{rack} overlap:"),
        format!("{node} at U40..U41"),
        format!("{panel} at U41..U42"),
    ] {
        assert!(
            diagnostic.message.contains(&witness),
            "{}",
            diagnostic.message
        );
    }
}

/// Frontier's measured Tcl stdout plus stderr with the per-module script of RT-ARCH-834
/// (galatheus; it was 8,030,714 with the global script after RT-ARCH-201). It is a function of the
/// design alone (no field of the loader's output depends on the clock). By formula: 53,786 bytes
/// before RT-ARCH-945, plus the loader's `TPATHS` record, which `emit` writes as the hex of each
/// field (two characters per byte), tab-joined, with a line end: 12 ("TPATHS") + 1 + 26 (the
/// 13-digit absolute stamp) + 1 + 2n (n = the decimal digits of Frontier's input_object_count; Frontier: input_object_count = 4,977,502, n = 7, from the stage-timing line `objects=4977502` of a run on xeon, 2026-11-21) + 1
/// = 41 + 2n = 55 bytes, so 53,786 + 55 = 53,841. Measured on xeon (2026-11-21): observed=53,841.
const MEASURED_OUTPUT_BYTES: u64 = 53_829;

#[test]
fn authored_budgets_below_measured_need_fail_closed() {
    // RT-ARCH-143 / RT-ARCH-204 / RT-ARCH-834: Frontier's per-module script (each body runs once
    // per distinct term) writes exactly 53,841 bytes of Tcl output (stdout plus stderr, measured
    // on galatheus; the global script wrote 8,030,714). Its authored 16 MiB output budget admits it
    // (the full-source oracle above). One byte below the measured need must
    // stop the same project as a typed resource limit, publishing nothing.
    let fixture = copied_with("examples/designs/showcase-frontier", |manifest| {
        assert!(
            manifest["resource_budgets"]["constraint_output_bytes"]
                .as_u64()
                .unwrap()
                >= MEASURED_OUTPUT_BYTES
        );
        manifest["resource_budgets"]["constraint_output_bytes"] = json!(MEASURED_OUTPUT_BYTES - 1);
    });
    let out = tempfile::tempdir().unwrap();
    let error = match fabric_engine::model_store::physical::build_archive(
        &fixture.path().join("design.v"),
        out.path(),
        Default::default(),
        false,
    ) {
        Ok(_) => panic!("an output budget one byte below the measured need must reject"),
        Err(error) => error,
    };
    let text = format!("{error:#}");
    assert!(
        text.contains(&format!(
            "output: observed={MEASURED_OUTPUT_BYTES} bytes configured={} bytes",
            MEASURED_OUTPUT_BYTES - 1
        )),
        "{text}"
    );
}

#[test]
#[ignore = "large: two full Frontier compiles; run explicitly (gate profile --include-ignored)"]
fn authored_output_budget_admits_measured_need_inclusively() {
    // RT-ARCH-204 / RT-ARCH-143 standing N and N+1 controls for the N-1 oracle
    // above: an output budget equal to Frontier's measured real Tcl output, and
    // one byte above it, must both admit the complete project. Together with
    // N-1 this pins the inclusive byte limit on a large real output.
    for budget in [MEASURED_OUTPUT_BYTES, MEASURED_OUTPUT_BYTES + 1] {
        let fixture = copied_with("examples/designs/showcase-frontier", |manifest| {
            assert!(
                manifest["resource_budgets"]["constraint_output_bytes"]
                    .as_u64()
                    .unwrap()
                    >= MEASURED_OUTPUT_BYTES + 1
            );
            manifest["resource_budgets"]["constraint_output_bytes"] = json!(budget);
        });
        let out = tempfile::tempdir().unwrap();
        if let Err(error) = fabric_engine::model_store::physical::build_archive(
            &fixture.path().join("design.v"),
            out.path(),
            Default::default(),
            false,
        ) {
            panic!("output budget {budget} (measured need {MEASURED_OUTPUT_BYTES}) must admit Frontier: {error:#}");
        }
    }
}

#[test]
#[ignore = "large: full-scale Colossus elaboration; run explicitly in release"]
fn colossus_builds_all_placements_from_its_unmodified_manifest() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/showcase-colossus/design.v");
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &fixture,
        out.path(),
        Default::default(),
        false,
    )
    .unwrap();
    assert_eq!(built.checks.instances, 1_145_868);
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}
