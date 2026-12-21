#![cfg(feature = "verilog")]
//! The Meta F16 designs (intent and structure counterparts) are verified by analysis
//! (RT-ARCH-809): the wiring is written as formulas of the authored dimensions and compared with
//! the built model, the inventory (optics, planes, racks) is derived from the same dimensions,
//! the product's graph distances are compared with an independent formula graph, and every
//! check is shown to reject deliberately wrong designs.
use fabric_model::{FabricDef, PortDirection};
use std::collections::BTreeSet;
use std::{fs, path::PathBuf};

include!("support/topology_analysis.rs");
use topo::{ends, sorted_pair};

mod rotating {
    include!("support/rotating_tier_formula.rs");
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The authored dimensions: leaf racks per row (32 leaves each, two per plane), 16 planes, 32
/// computers per row (two per rack), one NIC per plane, 16 uplinks per leaf, 16 spines per plane.
#[derive(Clone)]
struct Spec {
    leaf_racks: Vec<usize>,
    planes: usize,
    hosts_per_row: usize,
    nodes_per_rack: usize,
    uplinks: usize,
    spines: usize,
    leaf_up_base: usize,
}

fn source() -> Spec {
    Spec {
        leaf_racks: vec![7, 1],
        planes: 16,
        hosts_per_row: 32,
        nodes_per_rack: 2,
        uplinks: 16,
        spines: 16,
        leaf_up_base: 64,
    }
}

impl Spec {
    fn rows(&self) -> usize {
        self.leaf_racks.len()
    }
    fn hosts(&self) -> usize {
        self.rows() * self.hosts_per_row
    }
    fn leaves(&self) -> usize {
        self.leaf_racks.iter().sum::<usize>() * 2 * self.planes
    }
    fn switches(&self) -> usize {
        self.leaves() + self.planes * self.spines
    }
    fn racks(&self) -> usize {
        self.rows() * self.hosts_per_row / self.nodes_per_rack
            + self.leaf_racks.iter().sum::<usize>()
            + self.planes
    }
    fn links(&self) -> usize {
        self.hosts() * self.planes + self.leaves() * self.uplinks
    }
}

fn nic(r: usize, n: usize, p: usize, s: &Spec) -> String {
    format!(
        "DC/HALL/rows[{r}]/row/racks[{}]/unit/nodes[{}]/unit/nic{p}",
        n / s.nodes_per_rack,
        n % s.nodes_per_rack
    )
}
fn leaf(r: usize, row_leaf: usize, port: usize) -> String {
    format!(
        "DC/HALL/rows[{r}]/row/leaf_racks[{}]/unit/leaves[{}]/unit/p{port}",
        row_leaf / 32,
        row_leaf % 32
    )
}
fn spine(p: usize, d: usize, port: usize) -> String {
    format!("DC/HALL/planes[{p}]/plane/spine_row/rack/spines[{d}]/unit/p{port}")
}

/// The expected links (port, port, length in mm) as formulas of the spec.
fn expected(s: &Spec) -> Vec<(String, String, u64)> {
    let mut links = Vec::new();
    let mut offset = 0;
    for (r, racks) in s.leaf_racks.iter().enumerate() {
        let per_plane = racks * 2; // leaves of one plane in this row
                                   // Computer `n` NIC `p` reaches the row's leaf `(n % per_plane) * planes + p` on port
                                   // `n / per_plane`.
        for n in 0..s.hosts_per_row {
            for p in 0..s.planes {
                links.push((
                    nic(r, n, p, s),
                    leaf(r, (n % per_plane) * s.planes + p, n / per_plane),
                    15000,
                ));
            }
        }
        // Hall leaf `h` (rows concatenated) serves plane `h % planes` as source `h / planes`;
        // uplink `k` leaves port `base + k` for the spine and spine port of the plane's rotating
        // tier (`rt_rotating_tier_ports(SOURCES=16, DESTINATIONS=spines, LINKS_PER_SOURCE=uplinks)`,
        // `rotating_tier_formula.rs`).
        for row_leaf in 0..racks * 32 {
            let h = offset + row_leaf;
            let (p, source) = (h % s.planes, h / s.planes);
            for k in 0..s.uplinks {
                let (d, port) = rotating::rotating_destination(source, k, s.spines, s.uplinks);
                links.push((
                    leaf(r, row_leaf, s.leaf_up_base + k),
                    spine(p, d, port),
                    45000,
                ));
            }
        }
        offset += racks * 32;
    }
    links
}

fn structure_violations(f: &FabricDef, s: &Spec, ordinals: bool) -> Vec<String> {
    let mut bad = topo::port_use_violations(f);
    bad.extend(topo::placement_violations(f));
    bad.extend(topo::rack_violations(f));
    bad.extend(topo::transceiver_violations(f));
    bad.extend(topo::role_violations(f));
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    note(
        f.computes.len() == s.hosts(),
        format!("hosts {}", f.computes.len()),
    );
    note(
        f.computes.iter().all(|c| c.ports.len() == s.planes),
        "one NIC per plane".into(),
    );
    note(
        f.switches.len() == s.switches(),
        format!("switches {}", f.switches.len()),
    );
    note(
        f.switches.iter().all(|d| d.ports.len() == 128),
        "switch radix".into(),
    );
    note(
        f.racks.len() == s.racks(),
        format!("racks {}", f.racks.len()),
    );
    note(f.panels.is_empty(), "no panels".into());
    note(
        f.connections.len() == s.links(),
        format!("links {}", f.connections.len()),
    );
    note(
        f.connectors.len() == 2 * s.links(),
        format!("connectors {}", f.connectors.len()),
    );
    note(
        f.connections
            .iter()
            .all(|c| c.positions == 12 && c.medium == fabric_model::CableMedium::Fiber),
        "12-position fiber".into(),
    );
    note(
        f.transceivers.len() == f.computes.len() * s.planes + f.switches.len() * 128,
        format!("transceivers {}", f.transceivers.len()),
    );
    // Planes: domain `plane{p}` is every computer's NIC `p`; the intent design also declares the
    // logical plane ordinal of each plane node, the structure leaves it unknown.
    note(
        f.required_reachability_domains.len() == s.planes,
        "domain count".into(),
    );
    for p in 0..s.planes {
        let want: BTreeSet<String> = (0..s.rows())
            .flat_map(|r| (0..s.hosts_per_row).map(move |n| (r, n)))
            .map(|(r, n)| nic(r, n, p, s))
            .collect();
        let got: BTreeSet<String> = f
            .required_reachability_domains
            .get(&format!("domain:plane{p}"))
            .map(|v| v.iter().cloned().collect())
            .unwrap_or_default();
        note(got == want, format!("plane {p} membership"));
        let node = f
            .graph_hierarchy
            .iter()
            .find(|n| n.path == format!("DC/HALL/planes[{p}]/plane"));
        note(
            node.is_some_and(|n| {
                n.logical_plane_ordinal == ordinals.then_some(p as u32).map(Into::into)
            }),
            format!("plane {p} ordinal"),
        );
    }
    let want: BTreeSet<(String, String, u64)> = expected(s)
        .into_iter()
        .map(|(a, b, l)| {
            let (a, b) = sorted_pair(a, b);
            (a, b, l)
        })
        .collect();
    let got: BTreeSet<(String, String, u64)> = f
        .connections
        .iter()
        .map(|c| {
            let (a, b) = ends(c);
            (a, b, c.length_nm.map_or(0, |l| l.nm() / 1_000_000))
        })
        .collect();
    note(
        got == want,
        format!(
            "wiring differs: {} vs {}, first missing {:?}",
            got.len(),
            want.len(),
            want.difference(&got).next()
        ),
    );
    bad
}

fn distance_violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    let hosts: Vec<String> = (0..s.rows())
        .flat_map(|r| (0..s.hosts_per_row).map(move |n| (r, n)))
        .map(|(r, n)| nic(r, n, 0, s))
        .collect();
    let node = |p: &str| {
        if p.contains("/nodes[") {
            p.to_owned()
        } else {
            topo::split(p).0.to_owned()
        }
    };
    let edges: Vec<(String, String)> = expected(s)
        .into_iter()
        .map(|(a, b, _)| (node(&a), node(&b)))
        .collect();
    topo::distance_violations(f, &hosts, &topo::device_hops(&hosts, &edges))
}

fn copied_project(counterpart: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "constraints.tcl"] {
        fs::copy(
            root().join("examples/designs").join(counterpart).join(file),
            directory.path().join(file),
        )
        .unwrap();
    }
    fs::create_dir(directory.path().join("lib")).unwrap();
    for (source, target) in [
        ("devices/meta_f16.v", "devices.v"),
        ("topologies/meta_f16.v", "topology.v"),
        ("topologies/rotating_tier.v", "rotating_tier.v"),
    ] {
        fs::copy(
            root().join("libraries").join(source),
            directory.path().join("lib").join(target),
        )
        .unwrap();
    }
    let path = directory.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    let original = root().join("examples/designs").join(counterpart);
    let mut specifications = Vec::new();
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        fs::copy(
            original.join(specification.as_str().unwrap()),
            directory.path().join(&name),
        )
        .unwrap();
        specifications.push(serde_json::Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    directory
}

#[test]
fn meta_f16_designs_satisfy_their_parameter_derived_structure() {
    let s = source();
    let mut wiring = Vec::new();
    // The intent design declares logical plane ordinals; the structure counterpart does not.
    for (counterpart, ordinals) in [("meta-f16-inspired", true), ("meta-f16-structure", false)] {
        use fabric_engine::model_store::physical;
        let project = copied_project(counterpart);
        let archive = tempfile::tempdir().unwrap();
        physical::build_archive(
            &project.path().join("design.v"),
            archive.path(),
            Default::default(),
            false,
        )
        .expect("full Meta F16 native source translation must exist");
        drop(project);
        let (_, db) = physical::open_archive(archive.path()).unwrap();
        let stored = physical::load_primary(&db).unwrap();
        physical::replay_authored_clauses(&db).unwrap();
        let fabric = stored.fabric().unwrap();
        let f = &fabric;
        assert_eq!(
            structure_violations(f, &s, ordinals),
            Vec::<String>::new(),
            "{counterpart}"
        );
        assert_eq!(
            distance_violations(f, &s),
            Vec::<String>::new(),
            "{counterpart}"
        );
        assert!(f
            .computes
            .iter()
            .all(|c| c.position_3d.is_none() && c.nvlink_ports.is_empty()));
        assert!(f
            .switches
            .iter()
            .all(|c| c.position_3d.is_none() && c.part.is_none()));
        wiring.push(topo::link_set(f));
        if ordinals {
            mutations_are_rejected(f, &s);
        }
    }
    // The two counterparts differ in declared plane facts, never in wiring.
    assert_eq!(wiring[0], wiring[1]);
}

/// Deliberately wrong designs: each must be flagged.
fn mutations_are_rejected(good: &FabricDef, s: &Spec) {
    let pos = |f: &FabricDef, pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
        f.connections.iter().position(|c| pred(c)).unwrap()
    };
    let host = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/nodes[") || c.dst_path.contains("/nodes[")
    };
    let up = |c: &fabric_model::ConnectionDef| !host(c);
    for (name, index) in [("host", pos(good, &host)), ("leaf-spine", pos(good, &up))] {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !structure_violations(&broken, s, true).is_empty(),
            "removed {name} link must reject"
        );
    }
    // The graph analysis alone sees plane 0's spine 3 cut off from every leaf.
    let mut cut = good.clone();
    cut.connections.retain(|c| {
        !c.dst_path
            .starts_with("DC/HALL/planes[0]/plane/spine_row/rack/spines[3]/")
    });
    assert!(
        !distance_violations(&cut, s).is_empty() || !structure_violations(&cut, s, true).is_empty()
    );
    let mut cut = good.clone();
    cut.connections
        .retain(|c| !(up(c) && c.src_path.contains("/leaf_racks[0]/unit/leaves[0]/")));
    assert!(
        !distance_violations(&cut, s).is_empty(),
        "isolated leaf must reject"
    );
    // A miswired pair: two leaf uplinks of different planes trade spine ports.
    let ups: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| up(c))
        .map(|(i, _)| i)
        .collect();
    let (a, b) = (ups[0], ups[ups.len() / 2]);
    let mut swapped = good.clone();
    let (da, db) = (
        swapped.connections[a].dst_path.clone(),
        swapped.connections[b].dst_path.clone(),
    );
    assert_ne!(da, db);
    swapped.connections[a].dst_path = db;
    swapped.connections[b].dst_path = da;
    assert!(
        !structure_violations(&swapped, s, true).is_empty(),
        "swapped endpoints must reject"
    );
    // Two uplinks landing on one spine trade its ports: the rotating-tier port is wrong.
    let traded = topo::same_device_port_swap(good, &ups).expect("a spine with two uplinks");
    assert!(
        !structure_violations(&traded, s, true).is_empty(),
        "uplinks trading ports on one spine must reject"
    );
    // Wrong arity.
    let wrong = Spec {
        uplinks: 8,
        ..s.clone()
    };
    assert!(
        !structure_violations(good, &wrong, true).is_empty(),
        "wrong arity must reject"
    );
    let wrong = Spec {
        leaf_racks: vec![6, 2],
        ..s.clone()
    };
    assert!(
        !structure_violations(good, &wrong, true).is_empty(),
        "wrong leaf population must reject"
    );
    assert!(
        !structure_violations(good, s, false).is_empty(),
        "declared plane ordinals must be required"
    );
    let mut role = good.clone();
    role.computes[0].ports[0].direction = PortDirection::Fabric;
    assert!(
        !structure_violations(&role, s, true).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    length.connections[pos(good, &up)].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !structure_violations(&length, s, true).is_empty(),
        "length mutation must reject"
    );
    let mut optics = good.clone();
    optics.transceivers.pop();
    assert!(
        !structure_violations(&optics, s, true).is_empty(),
        "missing optic must reject"
    );
}
