//! RT-ARCH-809: analysis of NVL-rack pods built from the design's own parameters, shared by the
//! GB200/GB300/NVL72 family tests. Nothing here reads a saved expansion.
//!
//! A pod is `computes` NVL compute trays (`nics` NIC ports each, split evenly over `planes`
//! rails) cabled to `leaves_per_plane` leaf switches per plane, which are cabled to
//! `uppers_per_plane` upper switches (tier `spine` or `core`) per plane. The expected wiring is
//! the balanced one the designs author: every plane's `E = computes * nics / planes` NIC ports
//! are dealt over its leaves (floor/ceil of `E / leaves`), every leaf has `leaf_uplinks` links
//! dealt over the plane's upper switches (floor/ceil), and no cable crosses planes.
#![allow(dead_code)]
use fabric_model::{FabricDef, PortDirection};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod nvl_rotating_tier {
    include!("rotating_tier_formula.rs");
}

#[derive(Clone, Debug)]
pub struct Pod {
    pub computes: usize,
    pub nics: usize,
    /// NIC ports that travel together (the two breakout legs of an NVL tray NIC: 2; one rail
    /// per port: 1). NIC `n` is on plane `(n / nic_group) % planes`.
    pub nic_group: usize,
    pub planes: usize,
    pub leaves_per_plane: usize,
    /// Name of the tier the NICs attach to (`leaf`, or `t0` in pods with one switching tier).
    pub leaf_tier: &'static str,
    pub leaf_uplinks: usize,
    pub upper_tier: &'static str,
    /// Authored length of every leaf-to-upper cable in mm, when the design states it.
    pub uplink_mm: Option<u64>,
    /// Rotating tier striping (`rt_rotating_tier_ports`): leaf `s` (in natural path order within
    /// its plane) link `j` (its uplink ports in ascending order) goes to the upper and the exact
    /// upper port of `rotating_tier_formula.rs`. Otherwise the links are dealt evenly
    /// (floor/ceil) over the uppers.
    pub rotating: bool,
    /// An authored uneven deal: leaf links to each upper switch of the plane, in natural order
    /// (the single-hall planar allocation: 12 faces to the first spine, 11 to each other).
    pub uplink_deal: Option<Vec<usize>>,
    pub uppers_per_plane: usize,
    /// NVLink trays per rack and GPU racks; zero racks means no NVLink domain.
    pub nvlink_racks: usize,
    pub trays_per_rack: usize,
    pub nvlink_trays_per_rack: usize,
    /// NVSwitch ASICs the model types per tray: 2 when the ASICs are typed chips, 1 when the
    /// tray is the NVLink node. Every GPU has 18 NVLinks, spread evenly over the nodes.
    pub asics_per_tray: usize,
    /// GPU packages per compute tray and NVLinks per GPU (a GPU's links are dealt evenly over
    /// the rack's NVSwitch nodes).
    pub gpus_per_compute: usize,
    pub links_per_gpu: usize,
}

impl Pod {
    pub fn endpoints_per_plane(&self) -> usize {
        self.computes * self.nics / self.planes
    }
}

/// Paths ordered by the numbers in them (`rack[2]` before `rack[10]`), the order the designs
/// number their devices in.
fn natural(path: &str) -> Vec<u64> {
    let mut keys = Vec::new();
    let mut run = String::new();
    for ch in path.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_digit() {
            run.push(ch);
        } else if !run.is_empty() {
            keys.push(run.parse().unwrap());
            run.clear();
        }
    }
    keys
}

fn dev(port: &str) -> &str {
    port.rsplit_once('/').unwrap().0
}

fn spread(total: usize, parts: usize) -> BTreeSet<usize> {
    BTreeSet::from([total / parts, total.div_ceil(parts)])
}

/// Every violation of the pod's structure. Empty means the fabric is right.
pub fn pod_violations(f: &FabricDef, p: &Pod) -> Vec<String> {
    let mut bad = Vec::new();
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    let e = p.endpoints_per_plane();
    note(
        f.computes.len() == p.computes,
        format!("computes {}", f.computes.len()),
    );
    note(
        f.computes
            .iter()
            .all(|c| c.num_nics as usize == p.nics && c.ports.len() == p.nics),
        "NIC count per compute".into(),
    );
    note(
        f.computes
            .iter()
            .flat_map(|c| &c.ports)
            .all(|x| x.direction == PortDirection::Up)
            && f.switches
                .iter()
                .flat_map(|s| &s.ports)
                .all(|x| x.direction == PortDirection::Fabric)
            && f.computes
                .iter()
                .flat_map(|c| &c.nvlink_ports)
                .all(|x| x.direction == PortDirection::Fabric),
        "port roles".into(),
    );
    let count = |tier: &str| f.switches.iter().filter(|s| s.tier == tier).count();
    note(
        count(p.leaf_tier) == p.planes * p.leaves_per_plane,
        format!("leaves {}", count(p.leaf_tier)),
    );
    note(
        count(p.upper_tier) == p.planes * p.uppers_per_plane,
        format!("{} count {}", p.upper_tier, count(p.upper_tier)),
    );
    note(
        count("nvlink") == p.nvlink_racks * p.nvlink_trays_per_rack,
        format!("nvlink trays {}", count("nvlink")),
    );
    let tiers: BTreeSet<&str> = f.switches.iter().map(|s| s.tier.as_str()).collect();
    note(
        tiers
            == BTreeSet::from([p.leaf_tier, p.upper_tier])
                .union(&if p.nvlink_racks > 0 {
                    BTreeSet::from(["nvlink"])
                } else {
                    BTreeSet::new()
                })
                .copied()
                .collect(),
        format!("tiers {tiers:?}"),
    );

    // Every cabled port is a device port and cabled once; classify each connection.
    let tier: BTreeMap<&str, &str> = f
        .switches
        .iter()
        .map(|s| (s.path.as_str(), s.tier.as_str()))
        .collect();
    let hosts: BTreeSet<&str> = f.computes.iter().map(|c| c.path.as_str()).collect();
    let mut used = BTreeMap::<&str, usize>::new();
    for c in &f.connections {
        *used.entry(&c.src_path).or_default() += 1;
        *used.entry(&c.dst_path).or_default() += 1;
    }
    note(
        used.values().all(|n| *n == 1),
        "a port is cabled twice".into(),
    );
    let device_ports: BTreeSet<&str> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|x| x.path.as_str()))
        .chain(
            f.switches
                .iter()
                .flat_map(|d| d.ports.iter().map(|x| x.path.as_str())),
        )
        .collect();
    note(
        used.keys().all(|x| device_ports.contains(x)),
        "cable on a non-device port".into(),
    );
    note(
        f.connections
            .iter()
            .all(|c| c.medium == fabric_model::CableMedium::Fiber),
        "fiber".into(),
    );

    // NIC -> plane by index; leaf -> its NIC set; uppers per leaf.
    let nic_plane = |port: &str| -> Option<usize> {
        let (device, name) = port.rsplit_once('/')?;
        let index: usize = name.strip_prefix("nic")?.parse().ok()?;
        hosts
            .contains(device)
            .then_some((index / p.nic_group) % p.planes)
    };
    let mut leaf_hosts: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut leaf_up: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut upper_leaves: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    // Per leaf: its uplinks as (leaf port, upper port) paths.
    let mut leaf_uplink_ports: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    let mut host_links = 0;
    for c in &f.connections {
        for (a, b) in [(&c.src_path, &c.dst_path), (&c.dst_path, &c.src_path)] {
            let (da, db) = (dev(a), dev(b));
            if tier.get(da) == Some(&p.leaf_tier) {
                if let Some(plane) = nic_plane(b) {
                    leaf_hosts.entry(da).or_default().push(plane);
                    host_links += 1;
                } else if tier.get(db) == Some(&p.upper_tier) {
                    *leaf_up.entry(da).or_default().entry(db).or_default() += 1;
                    upper_leaves.entry(db).or_default().insert(da);
                    leaf_uplink_ports.entry(da).or_default().push((a, b));
                }
            }
        }
    }
    note(
        host_links == p.planes * e,
        format!("host links {host_links} != {}", p.planes * e),
    );
    note(
        f.connections.len() == host_links + p.planes * p.leaves_per_plane * p.leaf_uplinks,
        format!("connections {}", f.connections.len()),
    );
    let mut leaf_plane: BTreeMap<&str, usize> = BTreeMap::new();
    for (leaf, planes) in &leaf_hosts {
        let set: BTreeSet<_> = planes.iter().collect();
        note(set.len() == 1, format!("leaf {leaf} mixes planes {set:?}"));
        leaf_plane.insert(leaf, *planes.first().unwrap());
    }
    for plane in 0..p.planes {
        let leaves: Vec<&str> = leaf_plane
            .iter()
            .filter(|(_, q)| **q == plane)
            .map(|(l, _)| *l)
            .collect();
        note(
            leaves.len() == p.leaves_per_plane,
            format!("plane {plane} leaves {}", leaves.len()),
        );
        let mut leaves_sorted = leaves.clone();
        leaves_sorted.sort_by_key(|l| natural(l));
        let loads: Vec<usize> = leaves.iter().map(|l| leaf_hosts[l].len()).collect();
        note(
            loads.iter().sum::<usize>() == e,
            format!("plane {plane} endpoints"),
        );
        note(
            loads
                .iter()
                .all(|l| spread(e, p.leaves_per_plane).contains(l)),
            format!("plane {plane} leaf loads {loads:?}"),
        );
        let uppers: BTreeSet<&str> = leaves
            .iter()
            .flat_map(|l| leaf_up.get(l).into_iter().flat_map(|m| m.keys().copied()))
            .collect();
        let mut uppers_sorted: Vec<&str> = uppers.iter().copied().collect();
        uppers_sorted.sort_by_key(|u| natural(u));
        note(
            uppers.len() == p.uppers_per_plane,
            format!("plane {plane} uppers {}", uppers.len()),
        );
        for l in &leaves {
            let up = leaf_up.get(l).cloned().unwrap_or_default();
            note(
                up.values().sum::<usize>() == p.leaf_uplinks,
                format!("{l} uplinks"),
            );
            if let Some(deal) = &p.uplink_deal {
                let got: Vec<usize> = uppers_sorted
                    .iter()
                    .map(|u| up.get(u).copied().unwrap_or(0))
                    .collect();
                note(&got == deal, format!("{l} uplink deal {got:?} != {deal:?}"));
            } else if p.rotating {
                let s_index = leaves_sorted.iter().position(|x| x == l).unwrap();
                let mut want = BTreeMap::<usize, usize>::new();
                for j in 0..p.leaf_uplinks {
                    *want.entry((s_index + j) % p.uppers_per_plane).or_default() += 1;
                }
                let got: BTreeMap<usize, usize> = uppers_sorted
                    .iter()
                    .enumerate()
                    .filter_map(|(d, u)| up.get(u).map(|n| (d, *n)))
                    .collect();
                note(
                    got == want,
                    format!("{l} rotating uplinks {got:?} != {want:?}"),
                );
                // The exact destination port of every link: the arithmetic of the HDL's
                // rotating tier, from the leaf's source ordinal and link ordinal.
                let mut links = leaf_uplink_ports.get(l).cloned().unwrap_or_default();
                links.sort_by_key(|(leaf_port, _)| natural(leaf_port));
                for (j, (_, upper_port)) in links.iter().enumerate() {
                    let (d, port) = nvl_rotating_tier::rotating_destination(
                        s_index,
                        j,
                        p.uppers_per_plane,
                        p.leaf_uplinks,
                    );
                    let want = format!("{}/p{port}", uppers_sorted[d % uppers_sorted.len()]);
                    if *upper_port != want {
                        note(
                            false,
                            format!("{l} uplink {j} lands on {upper_port}, not {want}"),
                        );
                        break;
                    }
                }
            } else {
                // Every upper of the plane gets floor/ceil of the leaf's uplinks.
                let per_upper = spread(p.leaf_uplinks, p.uppers_per_plane);
                note(
                    uppers
                        .iter()
                        .all(|u| per_upper.contains(&up.get(u).copied().unwrap_or(0))),
                    format!("{l} uplink spread {up:?}"),
                );
            }
        }
        let degrees: Vec<usize> = uppers
            .iter()
            .map(|u| {
                leaf_up
                    .iter()
                    .filter(|(l, _)| leaves.contains(l))
                    .map(|(_, m)| m.get(u).copied().unwrap_or(0))
                    .sum()
            })
            .collect();
        note(
            p.rotating
                || p.uplink_deal.is_some()
                || degrees.iter().all(|d| {
                    spread(p.leaves_per_plane * p.leaf_uplinks, p.uppers_per_plane).contains(d)
                }),
            format!("plane {plane} upper degrees {degrees:?}"),
        );
    }
    note(
        upper_leaves.values().all(|ls| {
            ls.iter()
                .map(|l| leaf_plane.get(l))
                .collect::<BTreeSet<_>>()
                .len()
                == 1
        }),
        "an upper switch joins two planes".into(),
    );
    // One length per tier pair.
    let lengths = |pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
        f.connections
            .iter()
            .filter(|c| pred(c))
            .map(|c| c.length_nm.map(|l| l.nm()))
            .collect::<BTreeSet<_>>()
    };
    let is_host = |c: &fabric_model::ConnectionDef| {
        nic_plane(&c.src_path).is_some() || nic_plane(&c.dst_path).is_some()
    };
    note(
        lengths(&|c| is_host(c)).len() == 1,
        "host cable lengths differ".into(),
    );
    note(
        lengths(&|c| !is_host(c)).len() == 1,
        "uplink cable lengths differ".into(),
    );
    if let Some(mm) = p.uplink_mm {
        note(
            lengths(&|c| !is_host(c)) == BTreeSet::from([Some(mm * 1_000_000)]),
            format!("uplink cable length is not the authored {mm} mm"),
        );
    }

    // Reachability domains: one per plane, exactly that plane's NIC ports.
    let domains: BTreeSet<BTreeSet<String>> = f
        .required_reachability_domains
        .values()
        .map(|v| v.iter().cloned().collect())
        .collect();
    let expected: BTreeSet<BTreeSet<String>> = (0..p.planes)
        .map(|plane| {
            f.computes
                .iter()
                .flat_map(|c| {
                    (0..p.nics)
                        .filter(move |n| (n / p.nic_group) % p.planes == plane)
                        .map(move |n| format!("{}/nic{n}", c.path))
                })
                .collect()
        })
        .collect();
    note(
        domains == expected,
        "reachability domains differ from the per-plane NIC sets".into(),
    );

    // NVLink domain: every rack's GPUs and NVSwitch ASICs form a complete bipartite graph.
    if p.nvlink_racks > 0 {
        bad.extend(nvlink_violations(f, p, None));
    }
    bad.extend(placement_violations(f));
    bad
}

/// Each NVLink owner (a rack) links every GPU package to every NVSwitch ASIC exactly once.
pub fn nvlink_violations(f: &FabricDef, p: &Pod, skip: Option<usize>) -> Vec<String> {
    use fabric_model::schema::NodeKind;
    let mut bad = Vec::new();
    let Ok(projection) = f.nvlink_projection() else {
        return vec!["nvlink projection fails".into()];
    };
    let Some(topology) = f.internal_topology.as_ref() else {
        return vec!["no internal topology".into()];
    };
    let mut links: BTreeMap<String, BTreeMap<(String, String), usize>> = BTreeMap::new();
    for (index, link) in topology.logical_links.iter().enumerate() {
        if skip == Some(index) {
            continue;
        }
        let a = &projection.ports[link.from_port.as_cow().as_ref()];
        let b = &projection.ports[link.to_port.as_cow().as_ref()];
        let (gpu, asic) = if a.kind == NodeKind::Gpu {
            (a, b)
        } else {
            (b, a)
        };
        if gpu.kind != NodeKind::Gpu || asic.kind != NodeKind::NvSwitch {
            bad.push("an NVLink joins something other than a GPU and an NVSwitch".into());
            continue;
        }
        *links
            .entry(link.owner_path.to_string())
            .or_default()
            .entry((gpu.path.clone(), asic.path.clone()))
            .or_default() += 1;
    }
    if links.len() != p.nvlink_racks {
        bad.push(format!(
            "NVLink owners {} != {}",
            links.len(),
            p.nvlink_racks
        ));
    }
    let gpus = p.trays_per_rack * p.gpus_per_compute;
    let nodes = p.nvlink_trays_per_rack * p.asics_per_tray;
    // Each GPU's links are dealt evenly over the rack's NVSwitch nodes.
    let multiplicity = p.links_per_gpu / nodes;
    for (owner, set) in &links {
        let g: BTreeSet<_> = set.keys().map(|x| &x.0).collect();
        let a: BTreeSet<_> = set.keys().map(|x| &x.1).collect();
        if g.len() != gpus
            || a.len() != nodes
            || set.len() != gpus * nodes
            || set.values().any(|m| *m != multiplicity)
        {
            bad.push(format!(
                "{owner}: {} gpus x {} nodes, {} pairs",
                g.len(),
                a.len(),
                set.len()
            ));
        }
    }
    bad
}

/// Placements: every device sits in a rack of the design at its own height; units never overlap.
pub fn placement_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let racks: BTreeSet<&str> = f.racks.iter().map(|r| r.id.as_str()).collect();
    let heights: BTreeMap<&str, u32> = f
        .computes
        .iter()
        .map(|d| (d.path.as_str(), d.height_u.unwrap_or(0)))
        .chain(
            f.switches
                .iter()
                .map(|d| (d.path.as_str(), d.height_u.unwrap_or(0))),
        )
        .collect();
    for (path, height) in &heights {
        match f.device_rack_placements.get(*path) {
            Some(x) if racks.contains(x.rack_path.as_str()) && x.height_u == *height => {}
            other => bad.push(format!("placement of {path}: {other:?}")),
        }
    }
    let mut by_rack: BTreeMap<&str, Vec<(u32, u32)>> = BTreeMap::new();
    for x in f.device_rack_placements.values() {
        by_rack
            .entry(&x.rack_path)
            .or_default()
            .push((x.start_u, x.start_u + x.height_u));
    }
    for (rack, mut spans) in by_rack {
        spans.sort();
        if !spans.windows(2).all(|w| w[0].1 <= w[1].0) {
            bad.push(format!("overlap in {rack}"));
        }
    }
    for panel in &f.panels {
        if !racks.contains(panel.rack_id.as_str()) {
            bad.push(format!("panel {} outside every rack", panel.id));
        }
    }
    bad
}

/// Hierarchy: every device, panel, rack and passive rack item is exactly one node of the right
/// kind whose parent is a node; a panel's and an item's parent is its rack.
pub fn hierarchy_violations(f: &FabricDef) -> Vec<String> {
    use fabric_model::schema::NodeKind;
    let mut bad = Vec::new();
    let mut nodes: BTreeMap<&str, (&NodeKind, Option<&str>)> = BTreeMap::new();
    for n in &f.graph_hierarchy {
        if nodes
            .insert(n.path.as_str(), (&n.kind, n.parent_path.as_deref()))
            .is_some()
        {
            bad.push(format!("{} appears twice in the hierarchy", n.path));
        }
    }
    let mut expect = |path: &str, kinds: &[NodeKind], parent: Option<&str>| match nodes.get(path) {
        None => bad.push(format!("{path} is not in the hierarchy")),
        Some((kind, actual)) => {
            if !kinds.contains(kind) {
                bad.push(format!("{path} has kind {kind:?}"));
            }
            if actual.is_some_and(|a| !nodes.contains_key(a)) || actual.is_none() {
                bad.push(format!("{path}: missing parent {actual:?}"));
            }
            if parent.is_some() && *actual != parent {
                bad.push(format!("{path}: parent {actual:?} != {parent:?}"));
            }
        }
    };
    for d in &f.computes {
        expect(&d.path, &[NodeKind::Compute], None);
    }
    for d in &f.switches {
        expect(&d.path, &[NodeKind::Switch, NodeKind::NvSwitch], None);
    }
    for r in &f.racks {
        expect(&r.id, &[NodeKind::Rack], None);
    }
    for x in &f.panels {
        expect(&x.id, &[NodeKind::PatchPanel], Some(&x.rack_id));
    }
    for x in &f.rack_equipment {
        expect(&x.path, &[NodeKind::RackEquipment], Some(&x.rack_path));
    }
    bad
}

/// Graph analysis on the built graph: all NICs of one plane are mutually reachable and no other
/// plane's NIC is reachable; distances between NICs of different computes take one value per
/// switching level that exists in the plane (leaf only, or leaf and upper tier), and the number of
/// NICs at the shortest distance equals the leaf's other hosts.
pub fn graph_violations(f: &FabricDef, p: &Pod) -> Vec<String> {
    use fabric_graph::EdgeSink;
    let out = tempfile::tempdir().unwrap();
    let Ok(count) = fabric_engine::graph_lowering_cardinality(f) else {
        return vec!["graph lowering cardinality".into()];
    };
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        out.path(),
        fabric_graph::TopologyMetadata {
            name: f.name.clone(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    let Ok(scope) = fabric_engine::native_reachability_scope_contract(f) else {
        return vec!["reachability scope".into()];
    };
    if fabric_engine::lower_fabric_to_graph(f, scope, &mut builder).is_err() {
        return vec!["graph lowering".into()];
    }
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(out.path()).unwrap();
    let mut bad = Vec::new();
    let vertex = |path: &str| graph.vertex_by_path(path).map(|v| v.index());
    let mut sample = vec![0, f.computes.len() - 1];
    sample.dedup();
    for ci in sample {
        for plane in 0..p.planes {
            let nic = format!("{}/nic{}", f.computes[ci].path, plane * p.nic_group);
            let Some(src) = vertex(&nic) else {
                bad.push(format!("no vertex {nic}"));
                continue;
            };
            let r = fabric_analysis::reachability::bfs_reachable_with_distances(
                &graph,
                src,
                &fabric_graph::FailureSet::new(),
            );
            let dist = r.distances.as_ref().unwrap();
            let mut same_plane = Vec::new();
            for (cj, c) in f.computes.iter().enumerate() {
                for n in 0..p.nics {
                    let Some(v) = vertex(&format!("{}/nic{n}", c.path)) else {
                        continue;
                    };
                    let d = dist[v as usize];
                    let in_plane = (n / p.nic_group) % p.planes == plane;
                    match (in_plane, d == u32::MAX) {
                        (true, true) => bad.push(format!("{nic} cannot reach plane NIC {cj}/{n}")),
                        (false, false) => {
                            bad.push(format!("{nic} reaches foreign-plane NIC {cj}/{n}"))
                        }
                        _ => {}
                    }
                    if in_plane && cj != ci && d != u32::MAX {
                        same_plane.push(d);
                    }
                }
            }
            let distinct: BTreeSet<u32> = same_plane.iter().copied().collect();
            let levels = if p.uppers_per_plane > 0 && p.leaves_per_plane > 1 {
                2
            } else {
                1
            };
            if distinct.len() > levels {
                bad.push(format!(
                    "{nic}: distances {distinct:?} exceed {levels} levels"
                ));
            }
            // The nearest NICs are the other hosts of this NIC's leaf: with `peers` of them in
            // the plane, exactly `peers` NICs sit at the shortest distance.
            let leaf_of = |port: &str| {
                f.connections.iter().find_map(|c| {
                    if c.src_path == port {
                        Some(split_device(&c.dst_path))
                    } else if c.dst_path == port {
                        Some(split_device(&c.src_path))
                    } else {
                        None
                    }
                })
            };
            let my_leaf = leaf_of(&nic);
            let peers = f
                .computes
                .iter()
                .enumerate()
                .filter(|(cj, _)| *cj != ci)
                .flat_map(|(_, c)| {
                    (0..p.nics)
                        .filter(|n| (n / p.nic_group) % p.planes == plane)
                        .map(move |n| format!("{}/nic{n}", c.path))
                })
                .filter(|port| leaf_of(port).is_some() && leaf_of(port) == my_leaf)
                .count();
            if let Some(near) = distinct.iter().next() {
                let at_near = same_plane.iter().filter(|d| *d == near).count();
                if peers > 0 && at_near != peers {
                    bad.push(format!(
                        "{nic}: {at_near} NICs at the nearest distance, {peers} share its leaf"
                    ));
                }
                if peers == 0 && at_near == 0 {
                    bad.push(format!("{nic}: no nearest NIC"));
                }
            } else if peers > 0 {
                bad.push(format!(
                    "{nic}: no reachable NIC but {peers} share its leaf"
                ));
            }
        }
    }
    bad
}

fn split_device(port: &str) -> &str {
    port.rsplit_once('/').map_or(port, |(device, _)| device)
}

pub fn all_violations(f: &FabricDef, p: &Pod) -> Vec<String> {
    let mut bad = pod_violations(f, p);
    bad.extend(hierarchy_violations(f));
    bad
}

/// Deliberately wrong pods: each must be flagged. `with_graph` also runs the graph analysis.
pub fn assert_wrong_pods_rejected(good: &FabricDef, p: &Pod, with_graph: bool) {
    let host_index = good
        .connections
        .iter()
        .position(|c| c.src_path.contains("/nic") || c.dst_path.contains("/nic"))
        .unwrap();
    let tier: BTreeMap<&str, &str> = good
        .switches
        .iter()
        .map(|s| (s.path.as_str(), s.tier.as_str()))
        .collect();
    let upper_index = good
        .connections
        .iter()
        .position(|c| {
            tier.get(dev(&c.src_path)) == Some(&p.upper_tier)
                || tier.get(dev(&c.dst_path)) == Some(&p.upper_tier)
        })
        .unwrap();
    for (name, index) in [("host", host_index), ("uplink", upper_index)] {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !pod_violations(&broken, p).is_empty(),
            "removed {name} link must reject"
        );
    }
    // Miswired pair: two host links of different planes trade their leaf ports.
    let is_nic = |path: &str| path.rsplit('/').next().unwrap().starts_with("nic");
    let hosts: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| is_nic(&c.src_path) || is_nic(&c.dst_path))
        .map(|(i, _)| i)
        .collect();
    let plane_of = |i: usize| -> usize {
        let c = &good.connections[i];
        let nic = if is_nic(&c.src_path) {
            &c.src_path
        } else {
            &c.dst_path
        };
        nic.rsplit('/')
            .next()
            .unwrap()
            .trim_start_matches("nic")
            .parse::<usize>()
            .unwrap()
            / p.nic_group
            % p.planes
    };
    let a = hosts[0];
    let mut swapped = good.clone();
    if p.planes > 1 {
        // Two host links of different planes trade their leaf ports.
        let a = hosts[0];
        let b = *hosts.iter().find(|i| plane_of(**i) != plane_of(a)).unwrap();
        let leaf_side = |c: &fabric_model::ConnectionDef| -> String {
            if is_nic(&c.src_path) {
                c.dst_path.clone()
            } else {
                c.src_path.clone()
            }
        };
        let set_leaf_side = |c: &mut fabric_model::ConnectionDef, value: String| {
            if is_nic(&c.src_path) {
                c.dst_path = value
            } else {
                c.src_path = value
            }
        };
        let (la, lb) = (
            leaf_side(&good.connections[a]),
            leaf_side(&good.connections[b]),
        );
        set_leaf_side(&mut swapped.connections[a], lb);
        set_leaf_side(&mut swapped.connections[b], la);
    } else {
        // One plane has no foreign plane: a host link and an uplink trade their far ends.
        let (a, b) = (hosts[0], upper_index);
        let (ea, eb) = (
            good.connections[a].dst_path.clone(),
            good.connections[b].dst_path.clone(),
        );
        swapped.connections[a].dst_path = eb;
        swapped.connections[b].dst_path = ea;
    }
    assert!(
        !pod_violations(&swapped, p).is_empty(),
        "miswired pair must reject"
    );
    // Rotating tier: two uplinks landing on one upper switch trade its ports. The switch-level
    // wiring is unchanged; only the exact rotating-tier destination ports are wrong.
    if p.rotating {
        let uplinks: Vec<usize> = good
            .connections
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                tier.get(dev(&c.src_path)) == Some(&p.upper_tier)
                    || tier.get(dev(&c.dst_path)) == Some(&p.upper_tier)
            })
            .map(|(i, _)| i)
            .collect();
        let upper_end = |c: &fabric_model::ConnectionDef| -> bool {
            tier.get(dev(&c.dst_path)) == Some(&p.upper_tier)
        };
        let mut traded = None;
        'search: for (n, &a) in uplinks.iter().enumerate() {
            for &b in &uplinks[n + 1..] {
                let (ca, cb) = (&good.connections[a], &good.connections[b]);
                let ua = if upper_end(ca) {
                    &ca.dst_path
                } else {
                    &ca.src_path
                };
                let ub = if upper_end(cb) {
                    &cb.dst_path
                } else {
                    &cb.src_path
                };
                if dev(ua) == dev(ub) && ua != ub {
                    let mut m = good.clone();
                    for (i, port) in [(a, ub.clone()), (b, ua.clone())] {
                        let c = &mut m.connections[i];
                        if upper_end(&good.connections[i]) {
                            c.dst_path = port;
                        } else {
                            c.src_path = port;
                        }
                    }
                    traded = Some(m);
                    break 'search;
                }
            }
        }
        let traded = traded.expect("an upper switch with two uplinks");
        assert!(
            !pod_violations(&traded, p).is_empty(),
            "uplinks trading ports on one upper switch must reject"
        );
    }
    // Wrong arity.
    for wrong in [
        Pod {
            leaves_per_plane: p.leaves_per_plane + 1,
            ..p.clone()
        },
        Pod {
            leaf_uplinks: p.leaf_uplinks + 1,
            ..p.clone()
        },
        Pod {
            planes: p.planes * 2,
            ..p.clone()
        },
    ] {
        assert!(
            !pod_violations(good, &wrong).is_empty(),
            "wrong arity must reject: {wrong:?}"
        );
    }
    let mut role = good.clone();
    role.computes[0].ports[0].direction = PortDirection::Fabric;
    assert!(
        !pod_violations(&role, p).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    length.connections[upper_index].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !pod_violations(&length, p).is_empty(),
        "length mutation must reject"
    );
    if p.nvlink_racks > 0 {
        assert!(
            !nvlink_violations(good, p, Some(0)).is_empty(),
            "a missing NVLink must reject"
        );
    }
    let mut dropped = good.clone();
    let victim = good.computes[0].path.clone();
    dropped.device_rack_placements.remove(&victim);
    assert!(
        !placement_violations(&dropped).is_empty(),
        "unplaced device must reject"
    );
    let mut unparented = good.clone();
    unparented
        .graph_hierarchy
        .retain(|n| n.path != good.racks[0].id);
    assert!(
        !hierarchy_violations(&unparented).is_empty(),
        "missing rack node must reject"
    );
    if with_graph {
        // The graph analysis alone sees a plane cut off its leaves.
        let mut cut = good.clone();
        let leaf = good
            .switches
            .iter()
            .find(|s| s.tier == p.leaf_tier)
            .unwrap()
            .path
            .clone();
        cut.connections.retain(|c| {
            !(dev(&c.src_path) == leaf
                && !c.dst_path.contains("/nic")
                && tier.get(dev(&c.dst_path)) == Some(&p.upper_tier)
                || dev(&c.dst_path) == leaf
                    && !c.src_path.contains("/nic")
                    && tier.get(dev(&c.src_path)) == Some(&p.upper_tier))
        });
        assert!(
            !graph_violations(&cut, p).is_empty() || !pod_violations(&cut, p).is_empty(),
            "isolated leaf must reject"
        );
        let mut gone = good.clone();
        gone.connections.remove(host_index);
        assert!(
            !graph_violations(&gone, p).is_empty(),
            "graph analysis must see a removed host link"
        );
        assert_eq!(graph_violations(good, p), Vec::<String>::new());
        // A shortcut cable between two hosts' plane-0 NICs of different leaves puts a NIC nearer
        // than the leaf's own hosts: the nearest-NIC count must disagree with the leaf's peers.
        let nic0 = |c: &FabricDef, i: usize| format!("{}/nic0", c.computes[i].path);
        let leaf_of = |c: &FabricDef, port: &str| {
            c.connections.iter().find_map(|k| {
                (k.src_path == port)
                    .then(|| split_device(&k.dst_path).to_owned())
                    .or_else(|| (k.dst_path == port).then(|| split_device(&k.src_path).to_owned()))
            })
        };
        let far = (1..good.computes.len())
            .find(|i| leaf_of(good, &nic0(good, *i)) != leaf_of(good, &nic0(good, 0)));
        if let Some(far) = far {
            let mut shortcut = good.clone();
            let mut link = shortcut.connections[host_index].clone();
            link.src_path = nic0(good, 0);
            link.dst_path = nic0(good, far);
            link.cable_name = Some("shortcut".into());
            link.segment_cable_ids = vec!["shortcut".into()];
            shortcut.connections.push(link);
            let found = graph_violations(&shortcut, p);
            assert!(
                found.iter().any(|m| m.contains("nearest")),
                "a shortcut NIC must reject by the nearest-NIC count: {found:?}"
            );
        }
    }
}

/// A pod whose compute racks reach one tier of switches (the "T0" racks) through a patch panel,
/// a trunk and a second patch panel, with no upper tier: `gb200_racks` racks of `trays` compute
/// trays, each tray's `nics` NIC ports split over `planes` planes (`nics / planes` per plane),
/// and `switches_per_plane` switches per plane housed `planes_per_t0_rack` planes to a switch
/// rack. Each rack's faces of a plane are dealt round-robin over that plane's switches in
/// face order `k = (nics / planes) * tray + face`, and each switch's ports are filled rack by
/// rack in that order.
#[derive(Clone, Debug)]
pub struct T0Pod {
    pub row: &'static str,
    pub gpu_racks: usize,
    pub trays: usize,
    pub nics: usize,
    pub planes: usize,
    pub planes_per_t0_rack: usize,
    pub switches_per_plane: usize,
    /// Cable segment lengths in mm: patch (twice) and trunk, from the specification.
    pub patch_mm: u64,
    pub trunk_mm: u64,
}

pub fn t0_violations(f: &FabricDef, p: &T0Pod) -> Vec<String> {
    let mut bad = Vec::new();
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    let per_plane = p.nics / p.planes;
    let t0_racks = p.planes / p.planes_per_t0_rack;
    let per_rack_faces = p.trays * per_plane;
    note(f.computes.len() == p.gpu_racks * p.trays, "computes".into());
    note(
        f.switches.iter().filter(|s| s.tier != "nvlink").count() == p.planes * p.switches_per_plane,
        "tier-0 switch count".into(),
    );
    note(
        f.connections.len() == f.computes.len() * p.nics,
        "one connection per NIC".into(),
    );
    // Panels: one per rack; compute panels carry every face of their rack, switch panels every
    // face that reaches their rack's planes.
    note(f.panels.len() == p.gpu_racks + t0_racks, "panels".into());
    for panel in &f.panels {
        let want = if panel.id.contains("/gpu_racks[") {
            p.trays * p.nics
        } else {
            p.gpu_racks * p.trays * p.nics / t0_racks
        };
        note(
            panel.positions as usize == want,
            format!("{} positions {}", panel.id, panel.positions),
        );
    }
    let row = p.row;
    let mut seen = BTreeMap::<String, usize>::new();
    for c in &f.connections {
        let (nic, switch_port) = if c.src_path.contains("/trays[") {
            (&c.src_path, &c.dst_path)
        } else {
            (&c.dst_path, &c.src_path)
        };
        let want = (|| -> Option<(String, usize)> {
            let rest = nic.strip_prefix(&format!("{row}/gpu_racks["))?;
            let (r, rest) = rest.split_once("]/unit/trays[")?;
            let (t, rest) = rest.split_once("]/unit/nic")?;
            let (r, t, n): (usize, usize, usize) =
                (r.parse().ok()?, t.parse().ok()?, rest.parse().ok()?);
            let (plane, f) = (n / per_plane, n % per_plane);
            let k = per_plane * t + f;
            let j = k % p.switches_per_plane;
            let faces = per_rack_faces / p.switches_per_plane
                + usize::from(j < per_rack_faces % p.switches_per_plane);
            let k_rank = k / p.switches_per_plane;
            let port = r * faces + k_rank;
            let rack = plane / p.planes_per_t0_rack;
            let switch = p.switches_per_plane * (plane % p.planes_per_t0_rack) + j;
            Some((
                format!("{row}/t0_racks[{rack}]/unit/t0_sw[{switch}]/unit/p{port}"),
                plane,
            ))
        })();
        match want {
            Some((port, _)) if &port == switch_port => {
                *seen.entry(port).or_default() += 1;
            }
            Some((port, _)) => note(false, format!("{nic} reaches {switch_port}, wanted {port}")),
            None => note(false, format!("unparsed NIC {nic}")),
        }
        note(
            c.medium == fabric_model::CableMedium::Fiber && c.positions == 8,
            "MPO-8 fiber".into(),
        );
        note(c.segment_cable_ids.len() == 3, format!("{nic}: segments"));
        note(
            c.length_nm.map(|l| l.nm()) == Some((2 * p.patch_mm + p.trunk_mm) * 1_000_000),
            format!("{nic}: end-to-end length"),
        );
    }
    note(
        seen.values().all(|n| *n == 1),
        "a switch port is cabled twice".into(),
    );
    note(seen.len() == f.connections.len(), "connections lost".into());
    let domains: BTreeSet<BTreeSet<String>> = f
        .required_reachability_domains
        .values()
        .map(|v| v.iter().cloned().collect())
        .collect();
    note(
        domains.len() == p.planes * p.switches_per_plane,
        format!("domains {}", domains.len()),
    );
    // Placement is checked when the design places its devices.
    if !f.device_rack_placements.is_empty() {
        bad.extend(placement_violations(f));
    }
    bad.extend(hierarchy_violations(f));
    bad
}

pub fn assert_wrong_t0_rejected(good: &FabricDef, p: &T0Pod) {
    let mut broken = good.clone();
    broken.connections.remove(0);
    assert!(
        !t0_violations(&broken, p).is_empty(),
        "removed link must reject"
    );
    let mut swapped = good.clone();
    let (a, b) = (
        0,
        good.connections
            .iter()
            .position(|c| {
                c.dst_path != good.connections[0].dst_path
                    && c.src_path.rsplit_once('/').unwrap().0
                        != good.connections[0].src_path.rsplit_once('/').unwrap().0
            })
            .unwrap(),
    );
    let (da, db) = (
        swapped.connections[a].dst_path.clone(),
        swapped.connections[b].dst_path.clone(),
    );
    swapped.connections[a].dst_path = db;
    swapped.connections[b].dst_path = da;
    assert!(
        !t0_violations(&swapped, p).is_empty(),
        "swapped endpoints must reject"
    );
    for wrong in [
        T0Pod {
            switches_per_plane: p.switches_per_plane + 1,
            ..p.clone()
        },
        T0Pod {
            trays: p.trays - 1,
            ..p.clone()
        },
        T0Pod {
            planes: p.planes / 2,
            ..p.clone()
        },
    ] {
        assert!(
            !t0_violations(good, &wrong).is_empty(),
            "wrong arity must reject: {wrong:?}"
        );
    }
    let mut length = good.clone();
    length.connections[0].length_nm = Some(fabric_model::Length::from_nm(1));
    assert!(
        !t0_violations(&length, p).is_empty(),
        "length mutation must reject"
    );
    let mut segment = good.clone();
    segment.connections[0].segment_cable_ids.pop();
    assert!(
        !t0_violations(&segment, p).is_empty(),
        "a missing segment must reject"
    );
    let mut panel = good.clone();
    panel.panels[0].positions -= 1;
    assert!(
        !t0_violations(&panel, p).is_empty(),
        "panel capacity mutation must reject"
    );
}

/// Each connection is three physical segments (patch into the compute rack's panel, trunk to the
/// switch rack's panel, patch to the switch port) with the specified lengths, in that order.
pub fn t0_chain_violations(
    f: &FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    p: &T0Pod,
) -> Vec<String> {
    let mut bad = Vec::new();
    let cables: BTreeMap<&str, _> = view.cables.iter().map(|c| (c.id.as_str(), c)).collect();
    let bind = |id: &fabric_model::connector_id::ConnectorId| {
        f.connectors
            .iter()
            .find(|k| k.id == *id)
            .and_then(|k| k.bind_port.clone())
    };
    for c in &f.connections {
        let (nic, port) = if c.src_path.contains("/trays[") {
            (&c.src_path, &c.dst_path)
        } else {
            (&c.dst_path, &c.src_path)
        };
        let segments: Vec<_> = c
            .segment_cable_ids
            .iter()
            .filter_map(|id| cables.get(id.as_str()))
            .collect();
        if segments.len() != 3 {
            bad.push(format!("{nic}: {} segments", segments.len()));
            continue;
        }
        let lengths: Vec<u64> = segments
            .iter()
            .map(|s| (s.length_m.unwrap_or(0.0) * 1000.0).round() as u64)
            .collect();
        if lengths != [p.patch_mm, p.trunk_mm, p.patch_mm] {
            bad.push(format!("{nic}: segment lengths {lengths:?}"));
        }
        let owner = |x: &str| x.rsplit_once('/').unwrap().0.to_owned();
        let compute_rack = nic.split("/trays[").next().unwrap().to_owned();
        let switch_rack = port.split("/t0_sw[").next().unwrap().to_owned();
        let ends = |s: &&&fabric_model::materialized::MvCable| {
            [bind(&s.connector_a), bind(&s.connector_b)]
        };
        let [a0, b0] = ends(&&segments[0]);
        let [a1, b1] = ends(&&segments[1]);
        let [a2, b2] = ends(&&segments[2]);
        let ok = a0.as_deref() == Some(nic.as_str())
            && b0.as_deref().map(owner) == Some(format!("{compute_rack}/PP1"))
            && a1.as_deref().map(owner) == Some(format!("{compute_rack}/PP1"))
            && b1.as_deref().map(owner) == Some(format!("{switch_rack}/PP1"))
            && a2.as_deref().map(owner) == Some(format!("{switch_rack}/PP1"))
            && b2.as_deref() == Some(port.as_str());
        if !ok {
            bad.push(format!(
                "{nic}: segment chain {a0:?} {b0:?} {a1:?} {b1:?} {a2:?} {b2:?}"
            ));
        }
    }
    bad
}
