#![cfg(feature = "verilog")]
//! The showcase-grid torus machines (Cray T3E, Blue Gene/L, Jaguar, Fugaku) are verified by
//! analysis, not by comparison with a saved expansion (RT-ARCH-809).
//!
//! Each machine is a 3-D wrapped torus of routers, one router per lattice node, node index in
//! mixed radix with dimension 0 fastest. The expected wiring is written below as formulas of the
//! dimensions: router `n` port `2+2d` ("d+") is cabled to the "d-" port `3+2d` of its successor
//! in dimension `d` (modulo the extent), and the computer of node `n` is cabled to router port 0.
//! The racks are filled in node order. The product's own analyses then check the build:
//! `validate_materialized`, the one required reachability domain, and the graph's shortest-path
//! distances between computer NICs against the ring-distance formula `2 + sum_d min(|dx|, D-|dx|)`.
//! `mutations_are_rejected` shows that wrong designs fail; it runs on small variants of every
//! machine built from the same library modules by overriding the dimensions.
use fabric_model::FabricDef;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::{fs, path::PathBuf, time::Instant};

include!("support/topology_analysis.rs");
use topo::*;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Machine {
    T3e,
    BlueGeneL,
    Jaguar,
    Fugaku,
}

/// The authored dimensions (the HDL parameters) of one machine.
#[derive(Clone, Copy, Debug)]
struct Torus {
    machine: Machine,
    dims: [usize; 3],
    /// Nodes that carry a computer; the others are router-only blades (Jaguar).
    endpoints: usize,
    racks_per_row: usize,
}

impl Torus {
    fn nodes(&self) -> usize {
        self.dims.iter().product()
    }
    /// Nodes per rack; a Fugaku rack is 8 shelves of 48 nodes (the last may be half a rack).
    fn rack_nodes(&self) -> usize {
        match self.machine {
            Machine::T3e | Machine::BlueGeneL => 32,
            Machine::Jaguar => 48,
            Machine::Fugaku => 384,
        }
    }
    fn racks(&self) -> usize {
        self.nodes().div_ceil(self.rack_nodes())
    }
    fn coords(&self, n: usize) -> [usize; 3] {
        [
            n % self.dims[0],
            n / self.dims[0] % self.dims[1],
            n / (self.dims[0] * self.dims[1]),
        ]
    }
    fn node(&self, c: [usize; 3]) -> usize {
        c[0] + self.dims[0] * (c[1] + self.dims[1] * c[2])
    }
    fn rack_path(&self, rack: usize) -> String {
        let (row, k) = (rack / self.racks_per_row, rack % self.racks_per_row);
        match self.machine {
            Machine::Fugaku => format!("DC/HALL/rows[{row}]/row/racks[{k}]/slot/rack"),
            _ => format!("DC/HALL/rows[{row}]/row/racks[{k}]/rack"),
        }
    }
    /// The device scope of node `n`: `<scope>/router` and `<scope>/cpu` (Fugaku: `tofu`/`a64fx`).
    fn scope(&self, n: usize) -> String {
        let (rack, i) = (n / self.rack_nodes(), n % self.rack_nodes());
        let (row, k) = (rack / self.racks_per_row, rack % self.racks_per_row);
        let base = format!("DC/HALL/rows[{row}]/row/racks[{k}]");
        match self.machine {
            Machine::T3e | Machine::BlueGeneL => format!("{base}/rack/blades[{i}]/blade"),
            Machine::Jaguar => format!("{base}/rack/blades[{i}]/slot/blade"),
            Machine::Fugaku => {
                format!(
                    "{base}/slot/rack/bank/blades[{}]/blade/nodes[{}]",
                    i / 48,
                    i % 48
                )
            }
        }
    }
    fn router(&self, n: usize) -> String {
        let name = if self.machine == Machine::Fugaku {
            "tofu"
        } else {
            "router"
        };
        format!("{}/{name}", self.scope(n))
    }
    fn cpu(&self, n: usize) -> Option<String> {
        let name = if self.machine == Machine::Fugaku {
            "a64fx"
        } else {
            "cpu"
        };
        (n < self.endpoints).then(|| format!("{}/{name}", self.scope(n)))
    }
    /// The successor of node `n` in dimension `d` (the lattice wraps in every dimension).
    fn successor(&self, n: usize, d: usize) -> usize {
        let mut c = self.coords(n);
        c[d] = (c[d] + 1) % self.dims[d];
        self.node(c)
    }
    /// The expected cables: (port, port, length in mm).
    fn links(&self) -> Vec<(String, String, u64)> {
        let mut links = Vec::new();
        for n in 0..self.nodes() {
            if let Some(cpu) = self.cpu(n) {
                links.push((
                    format!("{cpu}/nic0"),
                    format!("{}/p0", self.router(n)),
                    1000,
                ));
            }
            for d in 0..3 {
                links.push((
                    format!("{}/p{}", self.router(n), 2 + 2 * d),
                    format!("{}/p{}", self.router(self.successor(n, d)), 3 + 2 * d),
                    2000,
                ));
            }
        }
        links
    }
    /// Device hops between the computers of two nodes: both endpoint cables plus the torus ring
    /// distance in every dimension.
    fn hops(&self, a: usize, b: usize) -> usize {
        let (x, y) = (self.coords(a), self.coords(b));
        2 + (0..3)
            .map(|d| {
                let delta = x[d].abs_diff(y[d]);
                delta.min(self.dims[d] - delta)
            })
            .sum::<usize>()
    }
    /// The nodes whose computers are checked pairwise on the graph: all of a small machine, a
    /// spread of sixteen otherwise.
    fn sample(&self) -> Vec<usize> {
        let count = self.endpoints.min(self.nodes());
        if count <= 40 {
            return (0..count).collect();
        }
        (0..16)
            .map(|i| (i * count / 16 + 7 * i) % count)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

fn sorted_pair_len(a: String, b: String, length: u64) -> (String, String, u64) {
    let (a, b) = sorted_pair(a, b);
    (a, b, length)
}

/// Every violation of the torus structure the spec requires. Empty means the fabric is right.
fn structure_violations(f: &FabricDef, t: &Torus) -> Vec<String> {
    let mut bad = Vec::new();
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    note(
        f.computes.len() == t.endpoints,
        format!("computers {}", f.computes.len()),
    );
    note(
        f.switches.len() == t.nodes(),
        format!("routers {}", f.switches.len()),
    );
    note(
        f.racks.len() == t.racks(),
        format!("racks {} != {}", f.racks.len(), t.racks()),
    );
    note(
        f.computes.iter().all(|c| c.ports.len() == 1),
        "one NIC per computer".into(),
    );
    note(
        f.switches.iter().all(|s| s.ports.len() == 8),
        "router radix 8".into(),
    );
    let routers: BTreeSet<&str> = f.switches.iter().map(|s| s.path.as_str()).collect();
    let expected: BTreeSet<String> = (0..t.nodes()).map(|n| t.router(n)).collect();
    note(
        routers
            .iter()
            .copied()
            .eq(expected.iter().map(String::as_str)),
        "router paths".into(),
    );
    let computers: BTreeSet<&str> = f.computes.iter().map(|c| c.path.as_str()).collect();
    let expected: BTreeSet<String> = (0..t.endpoints).filter_map(|n| t.cpu(n)).collect();
    note(
        computers
            .iter()
            .copied()
            .eq(expected.iter().map(String::as_str)),
        "computer paths".into(),
    );
    // The racks hold the nodes in order: every rack id is one of the formula racks.
    let racks: BTreeSet<&str> = f.racks.iter().map(|r| r.id.as_str()).collect();
    let expected: BTreeSet<String> = (0..t.racks()).map(|r| t.rack_path(r)).collect();
    note(
        racks
            .iter()
            .copied()
            .eq(expected.iter().map(String::as_str)),
        "rack paths".into(),
    );
    note(
        f.connections
            .iter()
            .all(|c| c.positions == 2 && c.medium == fabric_model::CableMedium::Fiber),
        "duplex fiber".into(),
    );

    // Wiring: the multiset of cables is exactly the formula's.
    let mut want: Vec<_> = t
        .links()
        .into_iter()
        .map(|(a, b, l)| sorted_pair_len(a, b, l))
        .collect();
    let mut got: Vec<_> = f
        .connections
        .iter()
        .map(|c| {
            sorted_pair_len(
                c.src_path.clone(),
                c.dst_path.clone(),
                c.length_nm.map_or(0, |l| l.nm() / 1_000_000),
            )
        })
        .collect();
    want.sort();
    got.sort();
    note(
        want.len() == got.len(),
        format!("cables {} != {}", got.len(), want.len()),
    );
    if let Some((w, g)) = want.iter().zip(&got).find(|(w, g)| w != g) {
        note(
            false,
            format!("first wiring difference: want {w:?}, got {g:?}"),
        );
    }
    bad.extend(port_use_violations(f));
    bad.extend(role_violations(f));
    bad.extend(plant_violations(f, t));
    // The one required reachability domain holds exactly every computer NIC.
    let domains: Vec<BTreeSet<&str>> = f
        .required_reachability_domains
        .values()
        .map(|m| m.iter().map(String::as_str).collect())
        .collect();
    let nics: BTreeSet<&str> = f
        .computes
        .iter()
        .flat_map(|c| c.ports.iter().map(|p| p.path.as_str()))
        .collect();
    if domains.len() != 1 || domains[0] != nics {
        bad.push(format!(
            "required reachability domains: {} (want one of {} NICs)",
            domains.len(),
            nics.len()
        ));
    }
    bad
}

/// Racks at their authored coordinates and rows (0.6 m along a row, 2.4 m between rows), device
/// heights equal to the specification's rack-unit facts, and one optic type per device class.
fn plant_violations(f: &FabricDef, t: &Torus) -> Vec<String> {
    let mut bad = Vec::new();
    for g in 0..t.racks() {
        let (row, k) = (g / t.racks_per_row, g % t.racks_per_row);
        let id = t.rack_path(g);
        let Some(rack) = f.racks.iter().find(|r| r.id == id) else {
            bad.push(format!("no rack {id}"));
            continue;
        };
        let at = rack.position_3d.is_some_and(|p| {
            (p.x - k as f64 * 0.6).abs() < 1e-9
                && p.y.abs() < 1e-9
                && (p.z - row as f64 * 2.4).abs() < 1e-9
        });
        if !at || rack.row.as_deref() != Some(&format!("DC/HALL/rows[{row}]/row")) {
            bad.push(format!("position or row of {id}"));
        }
    }
    // Device heights from the specification facts.
    let name = match t.machine {
        Machine::T3e => "showcase-cray-t3e",
        Machine::BlueGeneL => "showcase-blue-gene-l",
        Machine::Jaguar => "showcase-jaguar",
        Machine::Fugaku => "showcase-fugaku",
    };
    let spec: Value = serde_json::from_slice(
        &fs::read(root().join(format!("specifications/configured/{name}.json"))).unwrap(),
    )
    .unwrap();
    let units = |kind: &str| -> BTreeSet<u64> {
        spec["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == kind)
            .filter_map(|c| c["facts"]["rack_units"]["value"]["literal"].as_u64())
            .collect()
    };
    let (computer_u, router_u) = (units("computer"), units("switch"));
    if computer_u.len() != 1 || router_u.len() != 1 {
        bad.push("specification rack units".into());
    } else {
        let (cu, ru) = (
            *computer_u.iter().next().unwrap(),
            *router_u.iter().next().unwrap(),
        );
        if f.computes
            .iter()
            .any(|d| d.height_u.map(u64::from) != Some(cu))
            || f.switches
                .iter()
                .any(|d| d.height_u.map(u64::from) != Some(ru))
        {
            bad.push("device heights differ from the specification".into());
        }
    }
    // One installed optic type (catalog entry, form factor, capacity, connector) per class.
    let class: std::collections::HashMap<&str, &str> = f
        .computes
        .iter()
        .map(|d| (d.path.as_str(), "nic"))
        .chain(f.switches.iter().map(|s| (s.path.as_str(), "router")))
        .collect();
    let mut kinds: std::collections::BTreeMap<&str, BTreeSet<String>> = Default::default();
    for x in &f.transceivers {
        let c = x
            .device_path
            .as_deref()
            .and_then(|d| class.get(d))
            .copied()
            .unwrap_or("?");
        kinds.entry(c).or_default().insert(format!(
            "{:?}/{:?}/{}/{:?}",
            x.catalog_ref, x.form_factor, x.capacity_bps, x.connector_types
        ));
    }
    if kinds.len() != 2 || kinds.values().any(|k| k.len() != 1) {
        bad.push(format!("optic types per class: {kinds:?}"));
    }
    bad
}

fn graph_violations(f: &FabricDef, t: &Torus) -> Vec<String> {
    let nodes = t.sample();
    let hosts: Vec<String> = nodes
        .iter()
        .map(|n| format!("{}/nic0", t.cpu(*n).unwrap()))
        .collect();
    let hops: Vec<Vec<usize>> = nodes
        .iter()
        .map(|a| nodes.iter().map(|b| t.hops(*a, *b)).collect())
        .collect();
    distance_violations(f, &hosts, &hops)
}

fn analyses(f: &FabricDef, t: &Torus) -> Vec<String> {
    let mut bad = structure_violations(f, t);
    bad.extend(graph_violations(f, t));
    bad
}

/// Deliberately wrong designs: each must be flagged by the analyses above.
fn mutations_are_rejected(good: &FabricDef, t: &Torus) {
    assert_eq!(analyses(good, t), Vec::<String>::new(), "{t:?}");
    let find = |f: &FabricDef, pred: &dyn Fn(&fabric_model::ConnectionDef) -> bool| {
        f.connections.iter().position(|c| pred(c)).unwrap()
    };
    let endpoint = find(good, &|c| {
        c.src_path.contains("/nic") || c.dst_path.contains("/nic")
    });
    // Removed links: an endpoint cable and a torus cable of each dimension.
    let mut removed = vec![("endpoint", endpoint)];
    for d in 0..3 {
        let port = format!("/p{}", 2 + 2 * d);
        removed.push((
            ["d0", "d1", "d2"][d],
            find(good, &|c| {
                c.src_path.ends_with(&port) || c.dst_path.ends_with(&port)
            }),
        ));
    }
    for (name, index) in removed {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !structure_violations(&broken, t).is_empty(),
            "removed {name} link must reject"
        );
    }
    // A removed ring link changes graph distances (graph analysis alone), when every node is sampled.
    if t.nodes() <= 40 && t.endpoints == t.nodes() {
        let mut broken = good.clone();
        broken
            .connections
            .remove(find(good, &|c| c.src_path.ends_with("/p2")));
        assert!(
            !graph_violations(&broken, t).is_empty(),
            "graph analysis must see a cut ring link"
        );
    }
    // Miswired pairs: two torus links trade destination ports; a "+" port cabled to a "+" port.
    let (a, b) = (
        find(good, &|c| c.src_path.ends_with("/p2")),
        find(good, &|c| c.src_path.ends_with("/p4")),
    );
    let mut swapped = good.clone();
    let (da, db) = (
        swapped.connections[a].dst_path.clone(),
        swapped.connections[b].dst_path.clone(),
    );
    assert_ne!(da, db);
    swapped.connections[a].dst_path = db;
    swapped.connections[b].dst_path = da;
    assert!(
        !analyses(&swapped, t).is_empty(),
        "swapped endpoints must reject"
    );
    let mut plus = good.clone();
    let c = &mut plus.connections[a];
    let (head, _) = c.dst_path.rsplit_once("/p").unwrap();
    c.dst_path = format!("{head}/p2");
    assert!(
        !structure_violations(&plus, t).is_empty(),
        "d+ to d+ must reject"
    );
    // Wrong arity: the same fabric against a lattice with another shape, or another population.
    let mut shape = *t;
    shape.dims.swap(0, 2);
    if shape.dims != t.dims {
        assert!(
            !structure_violations(good, &shape).is_empty(),
            "wrong lattice shape must reject"
        );
    }
    let mut population = *t;
    population.endpoints = t.endpoints.saturating_sub(1);
    assert!(
        !structure_violations(good, &population).is_empty(),
        "wrong population must reject"
    );
    let mut short = good.clone();
    short.switches[0].ports.pop();
    assert!(
        !structure_violations(&short, t).is_empty(),
        "short router must reject"
    );
    // A wrong role and a wrong cable length.
    let mut role = good.clone();
    role.computes[0].ports[0].direction = fabric_model::PortDirection::Fabric;
    assert!(
        !structure_violations(&role, t).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    length.connections[a].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !structure_violations(&length, t).is_empty(),
        "length mutation must reject"
    );
    // Rack coordinate, rack row, device height and installed optic.
    let mut moved = good.clone();
    moved.racks[0].position_3d.as_mut().unwrap().x += 0.6;
    assert!(
        !structure_violations(&moved, t).is_empty(),
        "rack coordinate mutation must reject"
    );
    let mut row = good.clone();
    row.racks[0].row = Some("DC/HALL/rows[9]/row".into());
    assert!(
        !structure_violations(&row, t).is_empty(),
        "rack row mutation must reject"
    );
    let mut tall = good.clone();
    tall.switches[0].height_u = Some(2);
    assert!(
        !structure_violations(&tall, t).is_empty(),
        "device height mutation must reject"
    );
    let mut optic = good.clone();
    optic.transceivers[0].catalog_ref = Some("OTHER-OPTIC".into());
    assert!(
        !structure_violations(&optic, t).is_empty(),
        "optic mutation must reject"
    );
    // A domain that lost a NIC.
    let mut domain = good.clone();
    let members = domain
        .required_reachability_domains
        .values_mut()
        .next()
        .unwrap();
    members.pop();
    assert!(
        !structure_violations(&domain, t).is_empty(),
        "short domain must reject"
    );
}

fn check(name: &str, project: &std::path::Path, t: &Torus, mutate: bool) {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    let started = Instant::now();
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(project, archive.path(), Default::default(), false)
        .unwrap_or_else(|e| panic!("native {name} must compile: {e:#}"));
    eprintln!("{name}: native build_archive {:?}", started.elapsed());
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    assert!(
        tables
            .component_bindings
            .values()
            .flat_map(|b| b["modes"].as_object().unwrap().values())
            .all(|m| m.get("lanes").is_none_or(Value::is_null)),
        "authored optical capacity must not invent electrical lane counts"
    );
    let fabric = stored.fabric().unwrap();
    let f = &fabric;
    let started = Instant::now();
    let violations = analyses(f, t);
    assert!(
        violations.is_empty(),
        "{name}: {:#?}",
        &violations[..violations.len().min(10)]
    );
    eprintln!("{name}: analyses {:?}", started.elapsed());
    assert!(f.device_rack_placements.is_empty());
    assert!(f.device_geometry.is_empty());
    assert!(f
        .computes
        .iter()
        .all(|d| d.position_3d.is_none() && d.part.is_none()));
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    // Cables: the logical cables plus none other; one transceiver per router and computer port.
    assert_eq!(view.cables.len(), f.connections.len());
    assert!(transceiver_violations(f).is_empty());
    assert!(fabric_trust::validate_materialized(f, &view).is_empty());
    drop(view);
    if mutate {
        mutations_are_rejected(f, t);
    }
    drop(fabric);
    drop(stored);
    drop(db);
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
}

const T3E: Torus = Torus {
    machine: Machine::T3e,
    dims: [8, 8, 32],
    endpoints: 2048,
    racks_per_row: 8,
};
const BGL: Torus = Torus {
    machine: Machine::BlueGeneL,
    dims: [32, 32, 64],
    endpoints: 65536,
    racks_per_row: 32,
};
const JAGUAR: Torus = Torus {
    machine: Machine::Jaguar,
    dims: [26, 24, 30],
    endpoints: 18688,
    racks_per_row: 20,
};
const FUGAKU: Torus = Torus {
    machine: Machine::Fugaku,
    dims: [24, 23, 24],
    endpoints: 13248,
    racks_per_row: 7,
};

fn shipped(name: &str, t: &Torus) {
    let project = root().join(format!("examples/designs/{name}/design.v"));
    assert!(
        project.is_file(),
        "missing complete native showcase-grid project for {name}"
    );
    check(name, &project, t, false);
}

#[test]
fn original_cray_t3e_has_complete_native_project() {
    shipped("showcase-cray-t3e", &T3E);
}

#[test]
fn original_jaguar_has_complete_native_project() {
    shipped("showcase-jaguar", &JAGUAR);
}

#[test]
fn original_blue_gene_l_has_complete_native_project() {
    shipped("showcase-blue-gene-l", &BGL);
}

#[test]
fn original_fugaku_has_complete_native_project() {
    shipped("showcase-fugaku", &FUGAKU);
}

/// The same library modules at small authored dimensions: every machine is built, verified and
/// then shown to reject wrong designs.
#[test]
fn small_machines_satisfy_the_torus_formulas_and_reject_wrong_designs() {
    let cases = [
        (
            "showcase-cray-t3e",
            Torus {
                dims: [4, 4, 2],
                endpoints: 32,
                ..T3E
            },
            json!({"D0": 4, "D1": 4, "D2": 2, "RACKS_PER_ROW": 8}),
        ),
        (
            "showcase-cray-t3e",
            Torus {
                dims: [4, 4, 4],
                endpoints: 64,
                ..T3E
            },
            json!({"D0": 4, "D1": 4, "D2": 4, "RACKS_PER_ROW": 8}),
        ),
        (
            "showcase-cray-t3e",
            Torus {
                dims: [8, 4, 4],
                endpoints: 128,
                ..T3E
            },
            json!({"D0": 8, "D1": 4, "D2": 4, "RACKS_PER_ROW": 8}),
        ),
        (
            "showcase-blue-gene-l",
            Torus {
                dims: [4, 4, 4],
                endpoints: 64,
                racks_per_row: 1,
                ..BGL
            },
            json!({"D0": 4, "D1": 4, "D2": 4, "RACKS_PER_ROW": 1}),
        ),
        (
            "showcase-jaguar",
            Torus {
                dims: [4, 4, 6],
                endpoints: 60,
                racks_per_row: 1,
                ..JAGUAR
            },
            json!({"D0": 4, "D1": 4, "D2": 6, "ENDPOINTS": 60, "RACKS_PER_ROW": 1}),
        ),
        (
            "showcase-jaguar",
            Torus {
                dims: [4, 6, 6],
                endpoints: 144,
                racks_per_row: 2,
                ..JAGUAR
            },
            json!({"D0": 4, "D1": 6, "D2": 6, "ENDPOINTS": 144, "RACKS_PER_ROW": 2}),
        ),
        (
            "showcase-fugaku",
            Torus {
                dims: [4, 4, 12],
                endpoints: 192,
                racks_per_row: 7,
                ..FUGAKU
            },
            json!({"D0": 4, "D1": 4, "D2": 12, "RACKS_PER_ROW": 7}),
        ),
        (
            "showcase-fugaku",
            Torus {
                dims: [8, 6, 8],
                endpoints: 384,
                racks_per_row: 7,
                ..FUGAKU
            },
            json!({"D0": 8, "D1": 6, "D2": 8, "RACKS_PER_ROW": 7}),
        ),
    ];
    for (name, torus, parameters) in cases {
        let copy = copied(name, parameters, None);
        check(
            &format!("{name} {:?}", torus.dims),
            &copy.path().join("design.v"),
            &torus,
            true,
        );
    }
}

/// Copy the T3E project with its two library files and specification, then
/// override parameters and optionally the manifest budgets.
fn copied(name: &str, parameters: Value, budgets: Option<Value>) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let project = root().join("examples/designs").join(name);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(project.join(file), temp.path().join(file)).unwrap();
    }
    fs::create_dir(temp.path().join("lib")).unwrap();
    for file in ["devices/showcase_grid.v", "topologies/torus_lattice.v"] {
        fs::copy(
            root().join("libraries").join(file),
            temp.path().join("lib").join(file.replace('/', "_")),
        )
        .unwrap();
    }
    fs::copy(
        root().join(format!("specifications/configured/{name}.json")),
        temp.path().join("spec.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["specifications"] = json!(["spec.json"]);
    manifest["parameters"] = parameters;
    if let Some(budgets) = budgets {
        manifest["resource_budgets"] = budgets;
    }
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

#[test]
fn torus_population_that_cannot_fill_whole_racks_is_rejected() {
    // 4x4x3 = 48 routers cannot fill 32-blade racks.
    let copy = copied_t3e(json!({"D0": 4, "D1": 4, "D2": 3, "RACKS_PER_ROW": 8}), None);
    let out = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        fabric_engine::model_store::physical::build_archive(
            &copy.path().join("design.v"),
            out.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("partial rack population must reject")
    );
    assert!(
        error.contains("rt_error_t3e_population_must_fill_32_blade_racks"),
        "{error}"
    );
    // A one-extent dimension is not a torus dimension.
    let copy = copied_t3e(
        json!({"D0": 32, "D1": 1, "D2": 1, "RACKS_PER_ROW": 8}),
        None,
    );
    let out = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        fabric_engine::model_store::physical::build_archive(
            &copy.path().join("design.v"),
            out.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("degenerate lattice must reject")
    );
    assert!(
        error.contains("rt_error_invalid_torus_lattice_dimensions"),
        "{error}"
    );
}

/// Authored manifest budgets bound the build in both directions; invalid
/// budgets are rejected at load rather than silently ignored.
#[test]
fn authored_resource_budgets_bound_constraint_evaluation() {
    let parameters = json!({"D0": 4, "D1": 4, "D2": 2, "RACKS_PER_ROW": 8});
    let control = copied_t3e(
        parameters.clone(),
        Some(json!({"constraint_commands": 1000000})),
    );
    let control_out = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &control.path().join("design.v"),
        control_out.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let tight = copied_t3e(parameters.clone(), Some(json!({"constraint_commands": 10})));
    let tight_out = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        fabric_engine::model_store::physical::build_archive(
            &tight.path().join("design.v"),
            tight_out.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("a tiny authored command budget must stop Tcl evaluation")
    );
    assert!(error.contains("command count limit exceeded"), "{error}");
    let zero = copied_t3e(parameters.clone(), Some(json!({"constraint_seconds": 0})));
    let zero_out = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        fabric_engine::model_store::physical::build_archive(
            &zero.path().join("design.v"),
            zero_out.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("zero budget must reject")
    );
    assert!(
        error.contains("constraint_seconds must be positive"),
        "{error}"
    );
    let unknown = copied_t3e(parameters, Some(json!({"solver_seconds": 5})));
    let unknown_out = tempfile::tempdir().unwrap();
    assert!(fabric_engine::model_store::physical::build_archive(
        &unknown.path().join("design.v"),
        unknown_out.path(),
        Default::default(),
        false,
    )
    .is_err());
}

fn copied_t3e(parameters: Value, budgets: Option<Value>) -> tempfile::TempDir {
    copied("showcase-cray-t3e", parameters, budgets)
}
