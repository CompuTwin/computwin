#![cfg(feature = "verilog")]
//! The InfiniBand rail designs are verified by analysis (RT-ARCH-809): the wiring is written as
//! formulas of the authored dimensions (switch radix, rails, rows, core tier) and compared with
//! the built model, the physical inventory (panels, cables, optics) is derived from the same
//! dimensions, the product's graph distances are compared with an independent formula graph, and
//! every check is shown to reject deliberately wrong designs.
use fabric_model::{FabricDef, PortDirection};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::{fs, path::PathBuf};

include!("support/topology_analysis.rs");
use topo::{ends, sorted_pair};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Authored dimensions: switch radix, rails (NICs per computer), rows of 64 computers, whether a
/// core tier exists. Everything else is derived.
#[derive(Clone, Copy)]
struct Spec {
    ports: usize,
    rails: usize,
    rows: usize,
    core_tier: bool,
}

impl Spec {
    const HOSTS_PER_ROW: usize = 64;
    fn down(&self) -> usize {
        self.ports / 2
    }
    /// Leaves per rail per row.
    fn leaves(&self) -> usize {
        Self::HOSTS_PER_ROW / self.down()
    }
    fn spines(&self) -> usize {
        self.rows * Self::HOSTS_PER_ROW
            / if self.core_tier {
                self.down()
            } else {
                self.ports
            }
    }
    fn cores(&self) -> usize {
        if self.core_tier {
            self.rows * Self::HOSTS_PER_ROW / self.ports
        } else {
            0
        }
    }
    fn hosts(&self) -> usize {
        self.rows * Self::HOSTS_PER_ROW
    }
    fn switches(&self) -> usize {
        self.rails * (self.rows * self.leaves() + self.spines() + self.cores())
    }
    fn leaf_racks(&self) -> usize {
        self.rows * self.rails * self.leaves()
    }
    fn racks(&self) -> usize {
        self.rows * 8 + self.leaf_racks() + self.rails * (self.spines() + self.cores())
    }
    fn upper_links(&self) -> usize {
        self.rails * self.spines() * self.down() * usize::from(self.core_tier)
    }
    fn links(&self) -> usize {
        self.hosts() * self.rails + self.leaf_racks() * self.down() + self.upper_links()
    }
    /// Three cable segments (patch, trunk, patch) per host link, one per switch link.
    fn cables(&self) -> usize {
        3 * self.hosts() * self.rails + self.leaf_racks() * self.down() + self.upper_links()
    }
}

const DESIGNS: [(&str, Spec); 4] = [
    (
        "ib-cluster-64",
        Spec {
            ports: 32,
            rails: 4,
            rows: 1,
            core_tier: false,
        },
    ),
    (
        "ib-nonblocking-64",
        Spec {
            ports: 64,
            rails: 2,
            rows: 1,
            core_tier: false,
        },
    ),
    (
        "ib-fat-tree-128",
        Spec {
            ports: 64,
            rails: 2,
            rows: 2,
            core_tier: false,
        },
    ),
    (
        "ib-cluster-256",
        Spec {
            ports: 64,
            rails: 2,
            rows: 4,
            core_tier: true,
        },
    ),
];

fn nic(r: usize, n: usize, p: usize) -> String {
    format!(
        "DC/HALL/rows[{r}]/row/racks[{}]/rack/nodes[{}]/node/nic{p}",
        n / 8,
        n % 8
    )
}
fn leaf(r: usize, p: usize, l: usize, port: usize) -> String {
    format!("DC/HALL/rows[{r}]/row/planes[{p}]/plane/racks[{l}]/rack/leaf/p{port}")
}
fn spine(p: usize, d: usize, port: usize) -> String {
    format!("DC/HALL/planes[{p}]/plane/spine_row/racks[{d}]/rack/spine/p{port}")
}
fn core(p: usize, c: usize, port: usize) -> String {
    format!("DC/HALL/planes[{p}]/plane/with_core/core_row/racks[{c}]/rack/core/p{port}")
}

/// A computer's face on its leaf's patch panel: the rank of its index among the computers that
/// share the leaf (`n % leaves`), ordered as decimal strings (the source's cable-key order).
fn leaf_face(n: usize, leaves: usize) -> usize {
    let mut same: Vec<String> = (0..Spec::HOSTS_PER_ROW)
        .filter(|j| j % leaves == n % leaves)
        .map(|j| j.to_string())
        .collect();
    same.sort();
    same.iter().position(|j| *j == n.to_string()).unwrap()
}

/// A computer's face on its rack's patch panel, per rail: the rank of its index among the eight
/// computers of the rack, ordered as decimal strings.
fn rack_face(n: usize) -> usize {
    let mut same: Vec<String> = (0..8).map(|j| (n / 8 * 8 + j).to_string()).collect();
    same.sort();
    same.iter().position(|j| *j == n.to_string()).unwrap()
}

/// The panel faces on the chain of computer `n` rail `p` of row `r`: both faces of its rack panel
/// and of its leaf panel (a face is entered and left at the same number).
fn host_faces(s: &Spec, r: usize, n: usize, p: usize) -> BTreeSet<String> {
    let rack = format!("DC/HALL/rows[{r}]/row/racks[{}]/rack/pp1", n / 8);
    let leaf = format!(
        "DC/HALL/rows[{r}]/row/planes[{p}]/plane/racks[{}]/rack/pp1",
        n % s.leaves()
    );
    let (c, l) = (p * 8 + rack_face(n), leaf_face(n, s.leaves()));
    [
        format!("{rack}/front{c}"),
        format!("{rack}/back{c}"),
        format!("{leaf}/front{l}"),
        format!("{leaf}/back{l}"),
    ]
    .into()
}

/// The expected links (port, port, length in mm) as formulas of the spec.
fn expected(s: &Spec) -> Vec<(String, String, u64)> {
    let mut links = Vec::new();
    let (down, leaves, spines, cores) = (s.down(), s.leaves(), s.spines(), s.cores());
    // Computer `n` rail `p` reaches leaf `n % leaves` of its row and rail on port `n / leaves`
    // (the panels' face numbering cancels between the leaf and the computer); the path is a 1 m
    // patch, a 3 m trunk and a 1 m patch. The faces used are checked separately.
    for r in 0..s.rows {
        for n in 0..Spec::HOSTS_PER_ROW {
            for p in 0..s.rails {
                links.push((nic(r, n, p), leaf(r, p, n % leaves, n / leaves), 5000));
            }
        }
    }
    // Leaf `l` of row `r` rail `p` uplink `k` leaves port `down + k` for spine
    // `(k + r * leaves + l) % spines`, spine port `(r * leaves + l) * (down / spines) + k / spines`.
    for r in 0..s.rows {
        for p in 0..s.rails {
            for l in 0..leaves {
                for k in 0..down {
                    links.push((
                        leaf(r, p, l, down + k),
                        spine(
                            p,
                            (k + r * leaves + l) % spines,
                            (r * leaves + l) * (down / spines) + k / spines,
                        ),
                        6000,
                    ));
                }
            }
        }
    }
    // Spine `x` uplink `k` leaves port `down + k` for core `(k + x) % cores`, core port
    // `x * (down / cores) + k / cores`.
    if s.core_tier {
        for p in 0..s.rails {
            for x in 0..spines {
                for k in 0..down {
                    links.push((
                        spine(p, x, down + k),
                        core(p, (k + x) % cores, x * (down / cores) + k / cores),
                        10000,
                    ));
                }
            }
        }
    }
    links
}

fn structure_violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut bad = topo::port_use_violations(f);
    bad.extend(topo::placement_violations(f));
    bad.extend(topo::rack_violations(f));
    bad.extend(topo::transceiver_violations(f));
    bad.extend(topo::role_violations(f));
    bad.extend(topo::panel_violations(f));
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
        f.computes.iter().all(|c| c.ports.len() == s.rails),
        "one NIC per rail".into(),
    );
    note(
        f.switches.len() == s.switches(),
        format!("switches {}", f.switches.len()),
    );
    note(
        f.switches.iter().all(|d| d.ports.len() == s.ports),
        "switch radix".into(),
    );
    note(
        f.racks.len() == s.racks(),
        format!("racks {}", f.racks.len()),
    );
    // A panel in every compute rack (one face per rail and computer) and every leaf rack (one
    // face per host port).
    note(
        f.panels.len() == s.rows * 8 + s.leaf_racks(),
        format!("panels {}", f.panels.len()),
    );
    let sizes: BTreeSet<usize> = f.panels.iter().map(|p| p.positions as usize).collect();
    note(
        sizes == BTreeSet::from([s.rails * 8, s.down()]),
        format!("panel sizes {sizes:?}"),
    );
    note(
        f.connections.len() == s.links(),
        format!("links {}", f.connections.len()),
    );
    note(
        f.connectors.len() == 2 * s.cables(),
        format!("connectors {}", f.connectors.len()),
    );
    note(
        f.connections
            .iter()
            .map(|c| c.segment_cable_ids.len())
            .sum::<usize>()
            == s.cables(),
        "segments per link".into(),
    );
    note(
        f.connections
            .iter()
            .all(|c| c.positions == 8 && c.medium == fabric_model::CableMedium::Fiber),
        "8-position fiber".into(),
    );
    note(
        f.transceivers.len() == f.computes.len() * s.rails + f.switches.len() * s.ports,
        format!("transceivers {}", f.transceivers.len()),
    );
    // Rails: domain `rail{p}` is every computer's NIC `p`; each plane declares its ordinal.
    note(
        f.required_reachability_domains.len() == s.rails,
        "domain count".into(),
    );
    for p in 0..s.rails {
        let want: BTreeSet<String> = (0..s.rows)
            .flat_map(|r| (0..Spec::HOSTS_PER_ROW).map(move |n| (r, n)))
            .map(|(r, n)| nic(r, n, p))
            .collect();
        let got: BTreeSet<String> = f
            .required_reachability_domains
            .get(&format!("domain:rail{p}"))
            .map(|v| v.iter().cloned().collect())
            .unwrap_or_default();
        note(got == want, format!("rail {p} membership"));
        let node = f
            .graph_hierarchy
            .iter()
            .find(|n| n.path == format!("DC/HALL/planes[{p}]/plane"));
        note(
            node.is_some_and(|n| n.logical_plane_ordinal.map(Into::into) == Some(p as u32)),
            format!("plane {p} ordinal"),
        );
    }
    let view = fabric_engine::materialization::materialize(f, Default::default()).ok();
    note(view.is_some(), "the model does not materialize".into());
    if let Some(view) = &view {
        let (chain_bad, faces) = topo::chain_analysis(f, view);
        note(
            chain_bad.is_empty(),
            format!("cable chains: {:?}", chain_bad.first()),
        );
        for r in 0..s.rows {
            for n in 0..Spec::HOSTS_PER_ROW {
                for p in 0..s.rails {
                    let (a, b) =
                        sorted_pair(nic(r, n, p), leaf(r, p, n % s.leaves(), n / s.leaves()));
                    let got: BTreeSet<String> = faces
                        .get(&(a, b))
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .collect();
                    note(
                        got == host_faces(s, r, n, p),
                        format!("panel faces of host {r}/{n}/{p}"),
                    );
                }
            }
        }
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
    let hosts: Vec<String> = (0..s.rows)
        .flat_map(|r| (0..Spec::HOSTS_PER_ROW).map(move |n| (r, n)))
        .map(|(r, n)| nic(r, n, 0))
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

/// Deliberately wrong designs: each must be flagged.
fn mutations_are_rejected(good: &FabricDef, s: &Spec) {
    let pos = |f: &FabricDef, pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
        f.connections.iter().position(|c| pred(c)).unwrap()
    };
    let host = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/nodes[") || c.dst_path.contains("/nodes[")
    };
    let upper = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/core/") || c.dst_path.contains("/core/")
    };
    let uplink = |c: &fabric_model::ConnectionDef| !host(c) && !upper(c);
    let mut cases = vec![
        ("host", pos(good, &host)),
        ("leaf-spine", pos(good, &uplink)),
    ];
    if s.core_tier {
        cases.push(("spine-core", pos(good, &upper)));
    }
    for (name, index) in cases {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !structure_violations(&broken, s).is_empty(),
            "removed {name} link must reject"
        );
    }
    // The graph analysis alone sees leaf 0 of row 0 cut off from the spines.
    let mut cut = good.clone();
    cut.connections
        .retain(|c| !(uplink(c) && c.src_path.contains("rows[0]/row/planes[0]/plane/racks[0]/")));
    assert!(
        !distance_violations(&cut, s).is_empty(),
        "isolated leaf must reject"
    );
    // A miswired pair: two uplinks trade spine ports.
    let ups: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| uplink(c))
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
        !structure_violations(&swapped, s).is_empty(),
        "swapped endpoints must reject"
    );
    // Two computers trade leaf ports (host-side miswire).
    let hs: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| host(c))
        .map(|(i, _)| i)
        .collect();
    let mut swapped = good.clone();
    let (ca, cb) = (hs[0], hs[hs.len() - 1]);
    let (sa, sb) = (
        swapped.connections[ca].src_path.clone(),
        swapped.connections[cb].src_path.clone(),
    );
    swapped.connections[ca].src_path = sb;
    swapped.connections[cb].src_path = sa;
    assert!(
        !structure_violations(&swapped, s).is_empty(),
        "swapped host ports must reject"
    );
    // Two host links trade cable chains: the cables no longer join their ends.
    let mut crossed = good.clone();
    let (sa, sb) = (
        crossed.connections[hs[0]].segment_cable_ids.clone(),
        crossed.connections[hs[hs.len() - 1]]
            .segment_cable_ids
            .clone(),
    );
    crossed.connections[hs[0]].segment_cable_ids = sb;
    crossed.connections[hs[hs.len() - 1]].segment_cable_ids = sa;
    assert!(
        !structure_violations(&crossed, s).is_empty(),
        "crossed cable chains must reject"
    );
    // Wrong arity and population.
    assert!(!structure_violations(
        good,
        &Spec {
            rails: s.rails + 1,
            ..*s
        }
    )
    .is_empty());
    assert!(!structure_violations(
        good,
        &Spec {
            rows: s.rows + 1,
            ..*s
        }
    )
    .is_empty());
    let mut role = good.clone();
    role.computes[0].ports[0].direction = PortDirection::Fabric;
    assert!(
        !structure_violations(&role, s).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    length.connections[pos(good, &uplink)].length_nm =
        Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !structure_violations(&length, s).is_empty(),
        "length mutation must reject"
    );
    let mut optics = good.clone();
    optics.transceivers.pop();
    assert!(
        !structure_violations(&optics, s).is_empty(),
        "missing optic must reject"
    );
    let mut panel = good.clone();
    panel.panels[0].back_ports.as_mut().unwrap().pop();
    assert!(
        !structure_violations(&panel, s).is_empty(),
        "short panel must reject"
    );
}

#[test]
fn native_infiniband_projects_satisfy_their_parameter_derived_structure() {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    for (name, spec) in DESIGNS {
        let entry = root().join(format!("examples/designs/{name}/design.v"));
        let archive = tempfile::tempdir().unwrap();
        let built = physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap_or_else(|e| panic!("native InfiniBand project {name} must compile: {e:#}"));
        let (_, db) = physical::open_archive(archive.path()).unwrap();
        let stored = physical::load_primary(&db).unwrap();
        let fabric = stored.fabric().unwrap();
        let f = &fabric;
        let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
        assert_eq!(
            structure_violations(f, &spec),
            Vec::<String>::new(),
            "{name}"
        );
        assert_eq!(
            distance_violations(f, &spec),
            Vec::<String>::new(),
            "{name}"
        );
        assert_eq!(view.cables.len(), spec.cables(), "{name} cables");
        assert!(f.device_geometry.is_empty());
        assert!(f
            .internal_topology
            .as_ref()
            .is_none_or(|t| t.instances.is_empty()));
        assert!(f
            .computes
            .iter()
            .all(|d| d.position_3d.is_none() && d.part.is_none()));
        assert!(f
            .switches
            .iter()
            .all(|d| d.position_3d.is_none() && d.part.is_none()));
        assert!(f
            .panels
            .iter()
            .all(|p| p.geometry.is_none() && p.position_3d.is_none() && p.part.is_none()));
        assert!(fabric_trust::validate_materialized(f, &view).is_empty());
        mutations_are_rejected(f, &spec);
        let replay = tempfile::tempdir().unwrap();
        assert_eq!(
            physical::rebuild_matching(&entry, replay.path(), ConstraintMode::Strict, &built.seal)
                .unwrap(),
            built.seal
        );
    }
}

#[test]
fn infiniband_rejects_population_or_tiers_outside_the_selected_pinouts() {
    for (rows, core_tier) in [(3, 0), (1, 1)] {
        let temp = tempfile::tempdir().unwrap();
        let project = root().join("examples/designs/ib-nonblocking-64");
        for file in ["design.v", "constraints.tcl"] {
            fs::copy(project.join(file), temp.path().join(file)).unwrap();
        }
        fs::create_dir(temp.path().join("lib")).unwrap();
        fs::copy(
            root().join("libraries/devices/infiniband.v"),
            temp.path().join("lib/devices.v"),
        )
        .unwrap();
        fs::copy(
            root().join("libraries/topologies/infiniband.v"),
            temp.path().join("lib/links.v"),
        )
        .unwrap();
        fs::copy(
            root().join("specifications/configured/infiniband.json"),
            temp.path().join("specs.json"),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
        manifest["parameters"] = json!({"ROWS":rows,"CORE_TIER":core_tier});
        manifest["library_dirs"] = json!(["lib"]);
        manifest["specifications"] = json!(["specs.json"]);
        fs::write(
            temp.path().join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let fail_archive = tempfile::tempdir().unwrap();
        let error = fabric_engine::model_store::physical::build_archive(
            &temp.path().join("design.v"),
            fail_archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("invalid InfiniBand population or tier count must fail");
        let error = format!("{error:#}");
        assert!(
            error.contains("rt_error_invalid_ib_population_or_tier_count"),
            "{error}"
        );
    }
}
