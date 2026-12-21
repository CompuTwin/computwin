#![cfg(feature = "verilog")]
//! The rotating-tier fat tree (`examples/designs/fat-tree-k4` and its structural twin) is verified
//! by analysis, not by comparison with a saved expansion (RT-ARCH-809).
//!
//! The expected wiring is written below as formulas of the design's own parameters (rows, racks,
//! hosts per rack, uplinks, spines, cores): a host attaches round-robin to the leaf racks of its
//! row, leaf `s` link `j` goes to spine `(s + j) % SPINES`, spine `d` uplink `j` goes to core
//! `(d + j) % CORES`, and every port is used at most once. The product's own analyses then check
//! the built model: `validate_materialized` and the graph's shortest-path distances, which are
//! compared with the hop distances of an independent graph built from the formulas.
//! Each family check is also shown to reject deliberately wrong designs.
use fabric_model::{FabricDef, PortDirection};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The authored dimensions of the design (the HDL parameters).
#[derive(Clone, Copy)]
struct Spec {
    rows: usize,
    racks_per_row: usize,
    hosts_per_rack: usize,
    leaf_uplinks: usize,
    spines: usize,
    spine_uplinks: usize,
    cores: usize,
}

const K4: Spec = Spec {
    rows: 2,
    racks_per_row: 4,
    hosts_per_rack: 2,
    leaf_uplinks: 2,
    spines: 8,
    spine_uplinks: 2,
    cores: 4,
};

impl Spec {
    fn leaves(&self) -> usize {
        self.rows * self.racks_per_row
    }
    fn hosts(&self) -> usize {
        self.leaves() * self.hosts_per_rack
    }
    /// Hosts on one leaf: each row's hosts are spread over that row's leaf racks.
    fn hosts_per_leaf(&self) -> usize {
        self.hosts_per_rack
    }
    fn spine_downlinks(&self) -> usize {
        self.leaves() * self.leaf_uplinks / self.spines
    }
    fn core_ports(&self) -> usize {
        self.spines * self.spine_uplinks / self.cores
    }
    fn switches(&self) -> usize {
        self.leaves() + self.spines + self.cores
    }
    /// Computer racks, leaf racks, one rack per spine and one per core.
    fn racks(&self) -> usize {
        2 * self.leaves() + self.spines + self.cores
    }
}

include!("support/rotating_tier_formula.rs");

fn host_path(s: &Spec, row: usize, n: usize) -> String {
    let (rack, node) = (n / s.hosts_per_rack, n % s.hosts_per_rack);
    format!("DC/HALL/rows[{row}]/row/racks[{rack}]/rack/nodes[{node}]/node")
}
fn leaf_path(row: usize, rack: usize) -> String {
    format!("DC/HALL/rows[{row}]/row/leaf_racks[{rack}]/rack/leaf")
}
fn spine_path(d: usize) -> String {
    format!("DC/HALL/spine_row/racks[{d}]/rack/spine")
}
fn core_path(c: usize) -> String {
    format!("DC/HALL/with_core/core_row/racks[{c}]/rack/core")
}

/// A connection endpoint as (device path, port name).
fn split(port: &str) -> (&str, &str) {
    port.rsplit_once('/').unwrap()
}
fn ends(connection: &fabric_model::ConnectionDef) -> (String, String) {
    let mut ends = [connection.src_path.clone(), connection.dst_path.clone()];
    ends.sort();
    let [a, b] = ends;
    (a, b)
}

/// One expected cable: the lower tier's exact port, the upper endpoint (an exact port for a host
/// link, a device for an uplink: the rotating-tier mapper chooses which of its ports), the cable
/// length in mm and the tier name.
struct Link {
    low_port: String,
    high: String,
    high_is_exact_port: bool,
    length_mm: u64,
    tier: &'static str,
}

/// The expected links, as formulas of the spec.
fn expected_links(s: &Spec) -> Vec<Link> {
    let mut links = Vec::new();
    // Host `n` of a row attaches to leaf rack `n % racks_per_row`, host-facing port `n / racks_per_row`.
    for row in 0..s.rows {
        for n in 0..s.racks_per_row * s.hosts_per_rack {
            let leaf = leaf_path(row, n % s.racks_per_row);
            links.push(Link {
                low_port: format!("{}/nic0", host_path(s, row, n)),
                high: format!("{leaf}/p{}", n / s.racks_per_row),
                high_is_exact_port: true,
                length_mm: 2000,
                tier: "host",
            });
        }
    }
    // Leaf `s` (row-major) uplink `j` leaves port `hosts_per_leaf + j` for spine `(s + j) % spines`.
    for leaf in 0..s.leaves() {
        for j in 0..s.leaf_uplinks {
            let device = leaf_path(leaf / s.racks_per_row, leaf % s.racks_per_row);
            // `rt_rotating_tier_ports(SOURCES=leaves, DESTINATIONS=spines, LINKS=uplinks)`
            let (spine, port) = rotating_destination(leaf, j, s.spines, s.leaf_uplinks);
            links.push(Link {
                low_port: format!("{device}/p{}", s.hosts_per_leaf() + j),
                high: format!("{}/p{port}", spine_path(spine)),
                high_is_exact_port: true,
                length_mm: 5000,
                tier: "leaf-spine",
            });
        }
    }
    // Spine `d` uplink `j` leaves port `downlinks + j` for core `(d + j) % cores`.
    for d in 0..s.spines {
        for j in 0..s.spine_uplinks {
            // `rt_rotating_tier_ports(SOURCES=spines, DESTINATIONS=cores, LINKS=uplinks)`
            let (core, port) = rotating_destination(d, j, s.cores, s.spine_uplinks);
            links.push(Link {
                low_port: format!("{}/p{}", spine_path(d), s.spine_downlinks() + j),
                high: format!("{}/p{port}", core_path(core)),
                high_is_exact_port: true,
                length_mm: 10000,
                tier: "spine-core",
            });
        }
    }
    links
}

/// Every violation of the fat-tree structure the spec requires. Empty means the fabric is right.
fn structure_violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut bad = Vec::new();
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    let tier = |name: &str| f.switches.iter().filter(|d| d.tier == name).count();
    note(
        f.computes.len() == s.hosts(),
        format!("hosts {} != {}", f.computes.len(), s.hosts()),
    );
    note(
        f.switches.len() == s.switches(),
        format!("switches {}", f.switches.len()),
    );
    note(tier("leaf") == s.leaves(), "leaf count".into());
    note(tier("spine") == s.spines, "spine count".into());
    note(tier("core") == s.cores, "core count".into());
    note(
        f.racks.len() == s.racks(),
        format!("racks {} != {}", f.racks.len(), s.racks()),
    );
    let ports = |tier: &str| -> BTreeSet<usize> {
        f.switches
            .iter()
            .filter(|d| d.tier == tier)
            .map(|d| d.ports.len())
            .collect()
    };
    note(
        ports("leaf") == BTreeSet::from([s.hosts_per_leaf() + s.leaf_uplinks]),
        "leaf radix".into(),
    );
    note(
        ports("spine") == BTreeSet::from([s.spine_downlinks() + s.spine_uplinks]),
        "spine radix".into(),
    );
    note(
        ports("core") == BTreeSet::from([s.core_ports()]),
        "core radix".into(),
    );
    note(
        f.computes.iter().all(|d| d.ports.len() == 1),
        "one NIC per host".into(),
    );
    note(
        f.computes
            .iter()
            .flat_map(|d| &d.ports)
            .all(|p| p.direction == PortDirection::Up)
            && f.switches
                .iter()
                .flat_map(|d| &d.ports)
                .all(|p| p.direction == PortDirection::Fabric),
        "port roles".into(),
    );

    // Each port is used by exactly one connection, and the unused-panel property holds.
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
        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
        .chain(
            f.switches
                .iter()
                .flat_map(|d| d.ports.iter().map(|p| p.path.as_str())),
        )
        .collect();
    note(
        used.keys().all(|p| device_ports.contains(p)),
        "cable on a non-device port".into(),
    );
    note(
        used.len() == device_ports.len(),
        "an uncabled device port".into(),
    );
    note(
        f.connections.len() == s.hosts() + s.leaves() * s.leaf_uplinks + s.spines * s.spine_uplinks,
        format!("connections {}", f.connections.len()),
    );
    note(
        f.connections
            .iter()
            .all(|c| c.positions == 2 && c.medium == fabric_model::CableMedium::Fiber),
        "duplex fiber".into(),
    );

    // Wiring: every expected link is realized by exactly one connection, and there is no other.
    let mut claimed = vec![false; f.connections.len()];
    for link in expected_links(s) {
        let found = f.connections.iter().enumerate().position(|(i, c)| {
            let matches = |low: &str, high: &str| {
                low == link.low_port
                    && if link.high_is_exact_port {
                        high == link.high
                    } else {
                        split(high).0 == link.high
                    }
                    && c.length_nm.map(|l| l.nm()) == Some(link.length_mm * 1_000_000)
            };
            !claimed[i] && (matches(&c.src_path, &c.dst_path) || matches(&c.dst_path, &c.src_path))
        });
        match found {
            Some(i) => claimed[i] = true,
            None => note(
                false,
                format!("missing {} link from {}", link.tier, link.low_port),
            ),
        }
    }
    note(
        claimed.iter().all(|c| *c),
        "a cable that no formula explains".into(),
    );
    // The mapper's port choice: leaf uplinks land on spine downlink ports (below `downlinks`) and
    // are all distinct, so each spine receives exactly `spine_downlinks` of them.
    let downlinks = s.spine_downlinks();
    for d in 0..s.spines {
        let landing: BTreeSet<usize> = f
            .connections
            .iter()
            .flat_map(|c| [&c.src_path, &c.dst_path])
            .filter(|p| split(p).0 == spine_path(d) && p.contains("/leaf") == false)
            .filter_map(|p| split(p).1[1..].parse().ok())
            .filter(|n| *n < downlinks)
            .collect();
        note(
            landing.len() == downlinks,
            format!("spine {d} downlink ports {landing:?}"),
        );
    }

    // Placement: every device is in a rack of the design, at its own height, without overlap.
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
            Some(p) if racks.contains(p.rack_path.as_str()) && p.height_u == *height => {}
            other => note(false, format!("placement of {path}: {other:?}")),
        }
    }
    // Devices and passive panels share the racks' units without overlap.
    let mut by_rack: BTreeMap<&str, Vec<(u32, u32)>> = BTreeMap::new();
    for p in f.device_rack_placements.values() {
        by_rack
            .entry(&p.rack_path)
            .or_default()
            .push((p.start_u, p.start_u + p.height_u));
    }
    for (rack, mut spans) in by_rack {
        spans.sort();
        note(
            spans.windows(2).all(|w| w[0].1 <= w[1].0),
            format!("overlap in {rack}"),
        );
    }
    bad
}

/// Independent device-level hop distances from the formula graph (no model involved).
fn expected_host_hops(s: &Spec) -> Vec<Vec<usize>> {
    let mut id = BTreeMap::<String, usize>::new();
    let mut edges = Vec::new();
    let node = |name: String, id: &mut BTreeMap<String, usize>| {
        let next = id.len();
        *id.entry(name).or_insert(next)
    };
    let mut hosts = Vec::new();
    for row in 0..s.rows {
        for n in 0..s.racks_per_row * s.hosts_per_rack {
            hosts.push(node(host_path(s, row, n), &mut id));
        }
    }
    for row in 0..s.rows {
        for n in 0..s.racks_per_row * s.hosts_per_rack {
            let (h, l) = (
                node(host_path(s, row, n), &mut id),
                node(leaf_path(row, n % s.racks_per_row), &mut id),
            );
            edges.push((h, l));
        }
    }
    for leaf in 0..s.leaves() {
        for j in 0..s.leaf_uplinks {
            let l = node(
                leaf_path(leaf / s.racks_per_row, leaf % s.racks_per_row),
                &mut id,
            );
            let d = node(spine_path((leaf + j) % s.spines), &mut id);
            edges.push((l, d));
        }
    }
    for d in 0..s.spines {
        for j in 0..s.spine_uplinks {
            let a = node(spine_path(d), &mut id);
            let c = node(core_path((d + j) % s.cores), &mut id);
            edges.push((a, c));
        }
    }
    let mut adj = vec![Vec::new(); id.len()];
    for (a, b) in edges {
        adj[a].push(b);
        adj[b].push(a);
    }
    hosts
        .iter()
        .map(|&h| {
            let mut dist = vec![usize::MAX; id.len()];
            dist[h] = 0;
            let mut queue = VecDeque::from([h]);
            while let Some(v) = queue.pop_front() {
                for &w in &adj[v] {
                    if dist[w] == usize::MAX {
                        dist[w] = dist[v] + 1;
                        queue.push_back(w);
                    }
                }
            }
            hosts.iter().map(|&o| dist[o]).collect()
        })
        .collect()
}

/// The product's graph distances between host NICs must be an affine image of the device hop
/// distances computed from the formulas: `d = base + step * (hops - 2) / 2`, with `base` and `step`
/// measured on the graph and equal for every pair.
fn graph_violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    use fabric_graph::EdgeSink;
    let mut bad = Vec::new();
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
    // Hosts in the same order as `expected_host_hops`: row-major by row, then host ordinal.
    let order: Vec<String> = (0..s.rows)
        .flat_map(|row| (0..s.racks_per_row * s.hosts_per_rack).map(move |n| (row, n)))
        .map(|(row, n)| format!("{}/nic0", host_path(s, row, n)))
        .collect();
    let vertex = |p: &str| graph.vertex_by_path(p).map(|v| v.index());
    let hops = expected_host_hops(s);
    let mut affine: Option<(i64, i64)> = None;
    for (i, a) in order.iter().enumerate() {
        let Some(src) = vertex(a) else {
            bad.push(format!("no vertex for {a}"));
            continue;
        };
        let result = fabric_analysis::reachability::bfs_reachable_with_distances(
            &graph,
            src,
            &fabric_graph::FailureSet::new(),
        );
        let dist = result.distances.as_ref().unwrap();
        for (j, b) in order.iter().enumerate() {
            let Some(dst) = vertex(b) else { continue };
            let d = i64::from(dist[dst as usize] as i32);
            if hops[i][j] == usize::MAX || dist[dst as usize] == u32::MAX {
                if (hops[i][j] == usize::MAX) != (dist[dst as usize] == u32::MAX) {
                    bad.push(format!("reachability {i}->{j}"));
                }
                continue;
            }
            if i == j {
                continue;
            }
            // First same-leaf pair (2 device hops) fixes the base; the next level fixes the step.
            let h = hops[i][j] as i64;
            if h == 2 && affine.is_none() {
                affine = Some((d, 0));
            }
            if let Some((base, step)) = affine {
                if h == 4 && step == 0 {
                    affine = Some((base, d - base));
                }
            }
        }
    }
    let Some((base, step)) = affine else {
        return vec!["no same-leaf host pair".into()];
    };
    for (i, a) in order.iter().enumerate() {
        let Some(src) = vertex(a) else { continue };
        let result = fabric_analysis::reachability::bfs_reachable_with_distances(
            &graph,
            src,
            &fabric_graph::FailureSet::new(),
        );
        let dist = result.distances.as_ref().unwrap();
        for (j, b) in order.iter().enumerate() {
            let Some(dst) = vertex(b) else { continue };
            if i != j && hops[i][j] != usize::MAX && dist[dst as usize] != u32::MAX {
                let expected = base + step * (hops[i][j] as i64 - 2) / 2;
                if i64::from(dist[dst as usize] as i32) != expected {
                    bad.push(format!(
                        "distance {i}->{j}: {} != {expected}",
                        dist[dst as usize]
                    ));
                    return bad;
                }
            }
        }
    }
    bad
}

fn analyses(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut bad = structure_violations(f, s);
    bad.extend(graph_violations(f, s));
    bad
}

#[test]
fn native_fat_tree_satisfies_its_parameter_derived_structure() {
    check_design(&root().join("examples/designs/fat-tree-k4/design.v"), false);
}

#[test]
fn structural_source_requires_rate_facts_and_explicit_control_has_the_same_structure() {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let path = root().join("tests/fixtures/verilog/fat-tree-source-incomplete/design.v");
    let fail_archive = tempfile::tempdir().unwrap();
    let error = physical::build_archive(&path, fail_archive.path(), ConstraintMode::Strict, false)
        .err()
        .expect("incomplete fat-tree source must reject");
    let diagnostic = fabric_engine::verilog_diagnostics::authoring_error(&error);
    assert_eq!(diagnostic.class, "authoring_error");
    assert_eq!(diagnostic.outcome, "failed");
    assert_eq!(diagnostic.authority.evidence_level, "diagnostic_only");
    assert!(format!("{error:#}").contains("no compatible physical protocol mode"));
    let control = structure_rate_control();
    check_design(&control.path().join("design.v"), true);
}

fn check_design(input: &std::path::Path, structure: bool) {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(input, archive.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|e| panic!("native fat tree must compile: {e:#}"));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let compiled_fabric = stored.fabric().unwrap();
    let fabric = &compiled_fabric;
    let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
    assert_eq!(analyses(fabric, &K4), Vec::<String>::new());
    // Transceivers: two per optical link in the source-equivalent design; the structural twin
    // carries unused passive panels (one per computer rack and leaf rack) instead.
    let links = fabric.connections.len();
    assert_eq!(
        fabric.transceivers.len(),
        if structure { 0 } else { 2 * links }
    );
    assert_eq!(
        view.panels.len(),
        if structure { K4.leaves() * 2 } else { 0 }
    );
    assert!(fabric
        .connections
        .iter()
        .all(|c| !c.src_path.contains("/panel") && !c.dst_path.contains("/panel")));
    assert!(fabric.device_geometry.is_empty());
    assert!(fabric
        .computes
        .iter()
        .all(|d| d.part.is_none() && d.position_3d.is_none()));
    assert!(fabric
        .switches
        .iter()
        .all(|d| d.part.is_none() && d.position_3d.is_none()));
    assert!(fabric_trust::validate_materialized(fabric, &view).is_empty());
    let replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(input, replay.path(), ConstraintMode::Strict, &built.seal)
            .unwrap(),
        built.seal
    );
    mutations_are_rejected(fabric);
}

/// Deliberately wrong designs: each must be flagged by the analyses above.
fn mutations_are_rejected(good: &FabricDef) {
    let kind = |f: &FabricDef, needle: &str| {
        f.connections
            .iter()
            .position(|c| c.src_path.contains(needle) || c.dst_path.contains(needle))
            .unwrap()
    };
    let first_host = kind(good, "/nodes[");
    let first_uplink = good
        .connections
        .iter()
        .position(|c| {
            c.src_path.contains("/leaf/") && c.dst_path.contains("/spine/")
                || c.src_path.contains("/spine/") && c.dst_path.contains("/leaf/")
        })
        .unwrap();
    let first_core = good
        .connections
        .iter()
        .position(|c| c.src_path.contains("/core/") || c.dst_path.contains("/core/"))
        .unwrap();
    // A removed link of each tier.
    for (name, index) in [
        ("host", first_host),
        ("leaf-spine", first_uplink),
        ("spine-core", first_core),
    ] {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !structure_violations(&broken, &K4).is_empty(),
            "removed {name} link must reject"
        );
    }
    // The graph analysis alone sees a removed leaf uplink pair: leaf 0 loses both spines.
    let mut isolated = good.clone();
    let leaf0 = format!("{}/", leaf_path(0, 0));
    isolated.connections.retain(|c| {
        !(c.src_path.starts_with(&leaf0) && c.dst_path.contains("/spine/")
            || c.dst_path.starts_with(&leaf0) && c.src_path.contains("/spine/"))
    });
    assert!(
        !graph_violations(&isolated, &K4).is_empty(),
        "isolated leaf must reject"
    );
    // A miswired pair: two leaf uplinks of different leaves trade spine ports.
    let uplinks: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| c.dst_path.contains("/spine/p") && c.src_path.contains("/leaf/"))
        .map(|(i, _)| i)
        .collect();
    let (a, b) = (uplinks[0], uplinks[uplinks.len() / 2]);
    let mut swapped = good.clone();
    let (da, db) = (
        swapped.connections[a].dst_path.clone(),
        swapped.connections[b].dst_path.clone(),
    );
    assert_ne!(da, db);
    swapped.connections[a].dst_path = db;
    swapped.connections[b].dst_path = da;
    assert!(
        !analyses(&swapped, &K4).is_empty(),
        "swapped endpoints must reject"
    );
    // Two leaf uplinks on the same spine trade spine ports (same device, so only the exact
    // rotating-tier port formula can see it).
    let landing: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| c.dst_path.contains("/spine/p") && c.src_path.contains("/leaf/"))
        .map(|(i, _)| i)
        .collect();
    let (x, y) = landing
        .iter()
        .flat_map(|x| landing.iter().map(move |y| (*x, *y)))
        .find(|(x, y)| {
            x < y
                && split(&good.connections[*x].dst_path).0
                    == split(&good.connections[*y].dst_path).0
        })
        .expect("two uplinks land on one spine");
    let mut same_spine = good.clone();
    let (dx, dy) = (
        same_spine.connections[x].dst_path.clone(),
        same_spine.connections[y].dst_path.clone(),
    );
    same_spine.connections[x].dst_path = dy;
    same_spine.connections[y].dst_path = dx;
    assert!(
        !structure_violations(&same_spine, &K4).is_empty(),
        "uplinks swapped on one spine must reject"
    );
    // A wrong arity: the design checked against a spec with three uplinks per leaf, and a spine
    // short of a port.
    let wrong = Spec {
        leaf_uplinks: 3,
        ..K4
    };
    assert!(
        !structure_violations(good, &wrong).is_empty(),
        "wrong leaf arity must reject"
    );
    let mut short = good.clone();
    short
        .switches
        .iter_mut()
        .find(|d| d.tier == "spine")
        .unwrap()
        .ports
        .pop();
    assert!(
        !structure_violations(&short, &K4).is_empty(),
        "short spine must reject"
    );
    // A wrong role on a host port.
    let mut role = good.clone();
    role.computes[0].ports[0].direction = PortDirection::Fabric;
    assert!(
        !structure_violations(&role, &K4).is_empty(),
        "role mutation must reject"
    );
    // A wrong length on one link.
    let mut length = good.clone();
    length.connections[first_core].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !structure_violations(&length, &K4).is_empty(),
        "length mutation must reject"
    );
    // A rack overlap: two devices of a rack that holds at least two share a unit.
    let mut overlap = good.clone();
    let mut by_rack: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (device, placement) in &good.device_rack_placements {
        by_rack
            .entry(placement.rack_path.clone())
            .or_default()
            .push(device.clone());
    }
    let pair = by_rack
        .values()
        .find(|devices| devices.len() >= 2)
        .expect("some rack holds two placed devices");
    let start = good.device_rack_placements[&pair[0]].start_u;
    overlap
        .device_rack_placements
        .get_mut(&pair[1])
        .unwrap()
        .start_u = start;
    assert!(
        !structure_violations(&overlap, &K4).is_empty(),
        "rack overlap must reject"
    );
}

// A test-only authored configuration, not a repair asserted about the original
// hardware. Only previously unknown rates and their provenance change; all
// remaining inventory, HDL connections and constraints stay source-equivalent.
fn structure_rate_control() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let original = root().join("tests/fixtures/verilog/fat-tree-source-incomplete");
    for name in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(name), directory.path().join(name)).unwrap();
    }
    fs::create_dir(directory.path().join("lib")).unwrap();
    for file in [
        "libraries/devices/fat_tree_structure.v",
        "libraries/topologies/rotating_tier.v",
    ] {
        fs::copy(
            root().join(file),
            directory
                .path()
                .join("lib")
                .join(std::path::Path::new(file).file_name().unwrap()),
        )
        .unwrap();
    }
    let spec_path = root().join("specifications/configured/fat-tree-structure.json");
    let mut specifications: Value = serde_json::from_slice(&fs::read(&spec_path).unwrap()).unwrap();
    for component in specifications["components"].as_array_mut().unwrap() {
        let kind = component["kind"].as_str().unwrap().to_owned();
        if let Some(modes) = component.get_mut("modes").and_then(Value::as_array_mut) {
            let mut changed = false;
            for mode in modes {
                assert!(mode["lanes"].is_null());
                if matches!(kind.as_str(), "switch" | "cable" | "panel") {
                    assert!(
                        mode["rate_bps"].is_null(),
                        "source hardware rate must remain unknown"
                    );
                }
                if kind == "panel" {
                    continue;
                }
                if mode["rate_bps"].is_null() {
                    mode["rate_bps"] = json!({"literal":100_000_000_000_u64});
                    changed = true;
                } else {
                    assert_eq!(mode["rate_bps"], json!({"literal":100_000_000_000_u64}));
                }
            }
            if changed {
                assert_ne!(component["kind"], "computer");
                component["source"] = json!({"title":"Test-only explicit 100G configuration", "reference":"fixture:rate-control-not-original-hardware", "revision":"1"});
            }
        }
    }
    fs::write(
        directory.path().join("specifications.json"),
        serde_json::to_vec(&specifications).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["specifications"] = json!(["specifications.json"]);
    fs::write(
        directory.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    directory
}
