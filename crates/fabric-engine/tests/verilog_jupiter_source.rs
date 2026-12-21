#![cfg(feature = "verilog")]
//! The Jupiter-inspired source design is verified by analysis (RT-ARCH-809): its wiring is written
//! below as formulas of the authored dimensions and compared with the built model, the model's
//! physical inventory (panels, cables, connectors, optics) is derived from the same dimensions,
//! the product's graph distances are compared with an independent formula graph, and every check
//! is shown to reject deliberately wrong designs.
use fabric_model::{FabricDef, PortDirection};
use std::collections::BTreeSet;
use std::path::PathBuf;

include!("support/topology_analysis.rs");
use topo::{ends, sorted_pair};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The authored dimensions of the hall.
#[derive(Clone, Copy)]
struct Spec {
    rows: usize,
    racks: usize,    // compute racks per row
    nodes: usize,    // computers per rack
    planes: usize,   // NICs per computer, one per plane
    leaves: usize,   // leaves per row (all in one leaf rack)
    leaf_up: usize,  // uplinks per leaf, on ports `leaf_down..`
    spines: usize,   // spines per plane
    spine_up: usize, // uplinks per spine
    cores: usize,    // cores per plane
}

const SOURCE: Spec = Spec {
    rows: 2,
    racks: 8,
    nodes: 16,
    planes: 2,
    leaves: 8,
    leaf_up: 32,
    spines: 8,
    spine_up: 32,
    cores: 4,
};

impl Spec {
    fn hosts(&self) -> usize {
        self.rows * self.racks * self.nodes
    }
    fn hosts_per_row(&self) -> usize {
        self.racks * self.nodes
    }
    fn leaf_down(&self) -> usize {
        self.hosts_per_row() * self.planes / self.leaves
    }
    fn switches(&self) -> usize {
        self.rows * self.leaves + self.planes * (self.spines + self.cores)
    }
    fn panels(&self) -> usize {
        self.rows * (self.racks + 1)
    }
    fn racks(&self) -> usize {
        self.rows * (self.racks + 1) + self.planes * 2
    }
    fn logical_links(&self) -> usize {
        self.hosts() * self.planes
            + self.rows * self.leaves * self.leaf_up
            + self.planes * self.spines * self.spine_up
    }
    /// Physical cables: three segments per host link (patch, trunk, patch), one per switch link.
    fn cables(&self) -> usize {
        3 * self.hosts() * self.planes
            + self.rows * self.leaves * self.leaf_up
            + self.planes * self.spines * self.spine_up
    }
}

fn nic(r: usize, q: usize, n: usize, p: usize) -> String {
    format!("DC/HALL/rows[{r}]/row/racks[{q}]/rack/nodes[{n}]/node/nic{p}")
}
fn leaf(r: usize, l: usize, port: usize) -> String {
    format!("DC/HALL/rows[{r}]/row/leaf_rack/leaves[{l}]/leaf/p{port}")
}
fn spine(p: usize, s: usize, port: usize) -> String {
    format!("DC/HALL/planes[{p}]/plane/spine_row/rack/spines[{s}]/spine/p{port}")
}
fn core(p: usize, c: usize, port: usize) -> String {
    format!("DC/HALL/planes[{p}]/plane/core_row/rack/cores[{c}]/core/p{port}")
}

/// The expected links (port, port, length in mm) as formulas of the spec.
fn expected(s: &Spec) -> Vec<(String, String, u64)> {
    let mut links = Vec::new();
    // Host `c = rack * nodes + node` NIC `p` reaches leaf `(c % 4) * planes + p` of its row on
    // port `c / 4`; the path is a 1 m patch, a 2 m trunk and a 1 m patch.
    for r in 0..s.rows {
        for q in 0..s.racks {
            for n in 0..s.nodes {
                for p in 0..s.planes {
                    let c = q * s.nodes + n;
                    links.push((
                        nic(r, q, n, p),
                        leaf(r, (c % 4) * s.planes + p, c / 4),
                        4000,
                    ));
                }
            }
        }
    }
    // Leaf `l` of row `r` serves plane `l % planes`; uplink `k` leaves port `leaf_down + k` for
    // spine `(r * 4 + l / 2 + k) % spines`, spine port `(r * 4 + l / 2) * 4 + k / 8`.
    for r in 0..s.rows {
        for l in 0..s.leaves {
            for k in 0..s.leaf_up {
                let group = r * 4 + l / s.planes;
                links.push((
                    leaf(r, l, s.leaf_down() + k),
                    spine(l % s.planes, (group + k) % s.spines, group * 4 + k / 8),
                    15000,
                ));
            }
        }
    }
    // Spine `x` uplink `k` leaves port `32 + k` for core `(x + k) % cores`, core port `x * 8 + k / 4`.
    for p in 0..s.planes {
        for x in 0..s.spines {
            for k in 0..s.spine_up {
                links.push((
                    spine(p, x, 32 + k),
                    core(p, (x + k) % s.cores, x * 8 + k / 4),
                    30000,
                ));
            }
        }
    }
    links
}

fn structure_violations(
    f: &FabricDef,
    s: &Spec,
    view: &fabric_model::materialized::MaterializedView,
) -> Vec<String> {
    let mut bad = topo::port_use_violations(f);
    bad.extend(topo::placement_violations(f));
    bad.extend(topo::rack_violations(f));
    bad.extend(topo::panel_violations(f));
    bad.extend(topo::transceiver_violations(f));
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
        f.computes
            .iter()
            .all(|c| c.ports.len() == s.planes && c.num_nvlink_ports == 0),
        "NICs".into(),
    );
    note(
        f.switches.len() == s.switches(),
        format!("switches {}", f.switches.len()),
    );
    note(
        f.switches.iter().all(|d| d.ports.len() == 64),
        "switch radix".into(),
    );
    note(
        f.racks.len() == s.racks(),
        format!("racks {}", f.racks.len()),
    );
    note(
        f.panels.len() == s.panels(),
        format!("panels {}", f.panels.len()),
    );
    // Compute-rack panels face one NIC per host (planes * nodes); the leaf panel one per
    // trunk (planes * hosts per row).
    let panel_positions: BTreeSet<usize> = f.panels.iter().map(|p| p.positions as usize).collect();
    note(
        panel_positions == BTreeSet::from([s.planes * s.nodes, s.planes * s.hosts_per_row()]),
        format!("panel sizes {panel_positions:?}"),
    );
    note(
        f.connections.len() == s.logical_links(),
        format!("links {}", f.connections.len()),
    );
    note(
        f.connections
            .iter()
            .all(|c| c.positions == 12 && c.medium == fabric_model::CableMedium::Fiber),
        "12-position fiber".into(),
    );
    note(
        view.cables.len() == s.cables(),
        format!("cables {}", view.cables.len()),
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
        f.transceivers.len() == f.computes.len() * s.planes + f.switches.len() * 64,
        format!("transceivers {}", f.transceivers.len()),
    );
    note(
        f.computes
            .iter()
            .flat_map(|d| &d.ports)
            .all(|p| p.direction == PortDirection::Up),
        "endpoint port roles".into(),
    );
    // Reachability domains: plane `p` is every computer's NIC `p`.
    note(
        f.required_reachability_domains.len() == s.planes,
        "domain count".into(),
    );
    for p in 0..s.planes {
        let want: BTreeSet<String> = (0..s.rows)
            .flat_map(|r| (0..s.racks).flat_map(move |q| (0..s.nodes).map(move |n| (r, q, n))))
            .map(|(r, q, n)| nic(r, q, n, p))
            .collect();
        let got: BTreeSet<String> = f
            .required_reachability_domains
            .get(&format!("domain:plane{p}"))
            .map(|v| v.iter().cloned().collect())
            .unwrap_or_default();
        note(got == want, format!("plane {p} membership"));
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
    // Host NICs (plane 0) and switches are the nodes of the formula graph.
    let mut hosts = Vec::new();
    for r in 0..s.rows {
        for q in 0..s.racks {
            for n in 0..s.nodes {
                hosts.push(nic(r, q, n, 0));
            }
        }
    }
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

fn analyses(f: &FabricDef, s: &Spec) -> Vec<String> {
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let mut bad = structure_violations(f, s, &view);
    bad.extend(distance_violations(f, s));
    bad
}

#[test]
fn jupiter_satisfies_its_parameter_derived_structure() {
    use fabric_engine::model_store::physical;
    let path = root().join("examples/designs/jupiter-source/design.v");
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(&path, archive.path(), Default::default(), false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    let disclosures = stored.disclosures().unwrap();
    let fabric = stored.fabric().unwrap();
    let f = &fabric;
    let mv = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(analyses(f, &SOURCE), Vec::<String>::new());
    assert!(mv
        .cables
        .iter()
        .all(|c| c.medium == fabric_model::CableMedium::Fiber));
    assert!(f
        .panels
        .iter()
        .all(|p| p.geometry.is_none() && p.position_3d.is_none() && p.part.is_none()));
    assert!(f
        .computes
        .iter()
        .all(|c| c.position_3d.is_none() && c.nvlink_ports.is_empty()));
    assert!(f
        .switches
        .iter()
        .all(|s| s.position_3d.is_none() && s.part.is_none()));
    assert!(f.internal_topology.as_ref().map_or(true, |t| {
        t.instances.is_empty() && t.logical_links.is_empty() && t.device_forwarding.is_empty()
    }));
    let errors = fabric_trust::validate_materialized(f, &mv);
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(disclosures.power_budgets.is_empty());
    for binding in tables.component_bindings.values() {
        assert!(!binding["facts"].as_object().unwrap().contains_key("power"));
    }
    mutations_are_rejected(f);
    let replay = tempfile::tempdir().unwrap();
    let rebuilt =
        physical::rebuild_matching(&path, replay.path(), Default::default(), &built.seal).unwrap();
    assert_eq!(rebuilt, built.seal);
    let (_, reopened_db) = physical::open_archive(replay.path()).unwrap();
    let restored_fabric = physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&restored_fabric).unwrap(),
        serde_json::to_value(f).unwrap()
    );
}

/// Deliberately wrong designs: each must be flagged.
fn mutations_are_rejected(good: &FabricDef) {
    let s = &SOURCE;
    let view =
        |f: &FabricDef| fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    let pos = |f: &FabricDef, pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
        f.connections.iter().position(|c| pred(c)).unwrap()
    };
    let host = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/nodes[") || c.dst_path.contains("/nodes[")
    };
    let spine_link = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/leaf/") && c.dst_path.contains("/spine/")
    };
    let core_link = |c: &fabric_model::ConnectionDef| {
        c.dst_path.contains("/core/") || c.src_path.contains("/core/")
    };
    for (name, index) in [
        ("host", pos(good, &host)),
        ("leaf-spine", pos(good, &spine_link)),
        ("spine-core", pos(good, &core_link)),
    ] {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !structure_violations(&broken, s, &view(&broken)).is_empty(),
            "removed {name} link must reject"
        );
    }
    // The graph analysis alone sees a leaf cut off from the spines.
    let mut cut = good.clone();
    cut.connections
        .retain(|c| !(c.src_path.contains("rows[0]/row/leaf_rack/leaves[0]/") && spine_link(c)));
    assert!(
        !distance_violations(&cut, s).is_empty(),
        "isolated leaf must reject"
    );
    // A miswired pair: two leaf uplinks of different leaves trade spine ports.
    let ups: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| spine_link(c))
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
        !structure_violations(&swapped, s, &view(&swapped)).is_empty(),
        "swapped endpoints must reject"
    );
    // Two host links trade leaf ports.
    let hs: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| host(c))
        .map(|(i, _)| i)
        .collect();
    let mut swapped = good.clone();
    let (da, db) = (
        swapped.connections[hs[0]].src_path.clone(),
        swapped.connections[hs[5]].src_path.clone(),
    );
    swapped.connections[hs[0]].src_path = db;
    swapped.connections[hs[5]].src_path = da;
    assert!(
        !structure_violations(&swapped, s, &view(&swapped)).is_empty(),
        "swapped host ports must reject"
    );
    // Wrong arity.
    let wrong = Spec { leaf_up: 16, ..*s };
    assert!(
        !structure_violations(good, &wrong, &view(good)).is_empty(),
        "wrong arity must reject"
    );
    let wrong = Spec { cores: 8, ..*s };
    assert!(
        !structure_violations(good, &wrong, &view(good)).is_empty(),
        "wrong core count must reject"
    );
    let mut role = good.clone();
    role.computes[0].ports[0].direction = PortDirection::Fabric;
    assert!(
        !structure_violations(&role, s, &view(good)).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    let i = pos(good, &core_link);
    length.connections[i].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !structure_violations(&length, s, &view(good)).is_empty(),
        "length mutation must reject"
    );
    // A missing optic and a panel with a short face list.
    let mut optics = good.clone();
    optics.transceivers.pop();
    assert!(
        !structure_violations(&optics, s, &view(good)).is_empty(),
        "missing optic must reject"
    );
    let mut panel = good.clone();
    panel.panels[0].back_ports.as_mut().unwrap().pop();
    assert!(
        !structure_violations(&panel, s, &view(good)).is_empty(),
        "short panel must reject"
    );
}
