#![cfg(feature = "verilog")]
//! The costed-procurement and failure-walkthrough fabrics are verified by analysis, not by a saved
//! expansion (RT-ARCH-809). Their HDL (`libraries/devices/procurement_failure.v`) wires `4 *
//! COMPUTERS` computers per plane to four leaves round-robin and each leaf to the spines by a
//! rotating tier; the formulas below are those parameters, and the product's own analyses
//! (`validate_materialized`, port-level hop distances) are checked against them.
use fabric_model::{FabricDef, PortDirection};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[derive(Clone, Copy)]
struct Spec {
    project: &'static str,
    computers_per_rack: usize,
    nics: usize,
    leaf_ports: usize,
    spine_ports: usize,
    spines_per_plane: usize,
    uplinks: usize,
    patch_mm: u64,
    trunk_mm: u64,
    uplink_mm: u64,
    /// Leaf and spine path prefixes per plane.
    planes: usize,
}

const RACKS: usize = 4;
const LEAVES: usize = 4;

const PROCUREMENT: Spec = Spec {
    project: "procurement-fabric",
    computers_per_rack: 4,
    nics: 2,
    leaf_ports: 48,
    spine_ports: 64,
    spines_per_plane: 2,
    uplinks: 4,
    patch_mm: 1000,
    trunk_mm: 5000,
    uplink_mm: 15000,
    planes: 2,
};
const FAILURE: Spec = Spec {
    project: "failure-demo",
    computers_per_rack: 2,
    nics: 1,
    leaf_ports: 32,
    spine_ports: 32,
    spines_per_plane: 2,
    uplinks: 2,
    patch_mm: 3000,
    trunk_mm: 5000,
    uplink_mm: 8000,
    planes: 1,
};

impl Spec {
    fn computers(&self) -> usize {
        RACKS * self.computers_per_rack
    }
    fn down(&self) -> usize {
        self.computers() / LEAVES
    }
    fn node(&self, c: usize, nic: usize) -> String {
        let (r, i) = (c / self.computers_per_rack, c % self.computers_per_rack);
        format!("DC/HALL/rows[0]/row/racks[{r}]/rack/nodes[{i}]/node/nic{nic}")
    }
    fn leaf(&self, plane: usize, l: usize) -> String {
        if self.planes == 1 {
            format!("DC/HALL/rows[0]/row/leaves[{l}]/rack/leaf")
        } else {
            format!("DC/HALL/leaf_row/planes[{plane}]/plane/leaves[{l}]/rack/leaf")
        }
    }
    fn spine(&self, plane: usize, s: usize) -> String {
        if self.planes == 1 {
            format!("DC/HALL/spine_row/spines[{s}]/rack/spine")
        } else {
            format!("DC/HALL/planes[{plane}]/plane/spine_row/spines[{s}]/rack/spine")
        }
    }
    /// Expected cables (sorted endpoint pair -> length in nm), as formulas of the parameters:
    /// computer `c` NIC `n` is on plane `n`, leaf `c % 4`, leaf port `c / 4`; leaf `l` uplink `k`
    /// leaves port `leaf_ports / 2 + k` for spine `(l + k) % spines`, port
    /// `l * (uplinks / spines) + k / spines`.
    fn links(&self) -> BTreeMap<[String; 2], u64> {
        let mut out = BTreeMap::new();
        let pair = |a: String, b: String| {
            let mut e = [a, b];
            e.sort();
            e
        };
        for c in 0..self.computers() {
            for n in 0..self.nics {
                let leaf = format!("{}/p{}", self.leaf(n, c % LEAVES), c / LEAVES);
                out.insert(
                    pair(self.node(c, n), leaf),
                    (2 * self.patch_mm + self.trunk_mm) * 1_000_000,
                );
            }
        }
        for plane in 0..self.planes {
            for l in 0..LEAVES {
                for k in 0..self.uplinks {
                    let up = format!("{}/p{}", self.leaf(plane, l), self.leaf_ports / 2 + k);
                    let spine = format!(
                        "{}/p{}",
                        self.spine(plane, (l + k) % self.spines_per_plane),
                        l * (self.uplinks / self.spines_per_plane) + k / self.spines_per_plane
                    );
                    out.insert(pair(up, spine), self.uplink_mm * 1_000_000);
                }
            }
        }
        out
    }
}

fn pair(a: &str, b: &str) -> [String; 2] {
    let mut e = [a.to_owned(), b.to_owned()];
    e.sort();
    e
}

fn device(port: &str) -> &str {
    port.rsplit_once('/').unwrap().0
}

/// Port-level hop distances from every computer NIC. Computers terminate paths (they do not relay
/// between their NICs), so an independent plane is unreachable.
fn nic_distances(f: &FabricDef) -> BTreeMap<String, BTreeMap<String, usize>> {
    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut link = |a: &str, b: &str| {
        adj.entry(a.to_owned()).or_default().push(b.to_owned());
        adj.entry(b.to_owned()).or_default().push(a.to_owned());
    };
    for c in &f.connections {
        link(
            device_vertex(f, &c.src_path).as_str(),
            device_vertex(f, &c.dst_path).as_str(),
        );
    }
    let nics: Vec<String> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|p| p.path.clone()))
        .collect();
    nics.iter()
        .map(|start| {
            let mut dist = BTreeMap::from([(start.clone(), 0usize)]);
            let mut queue = VecDeque::from([start.clone()]);
            while let Some(v) = queue.pop_front() {
                for w in adj.get(&v).into_iter().flatten() {
                    if !dist.contains_key(w) {
                        dist.insert(w.clone(), dist[&v] + 1);
                        queue.push_back(w.clone());
                    }
                }
            }
            let reached = nics
                .iter()
                .filter_map(|n| dist.get(n).map(|d| (n.clone(), *d)))
                .collect();
            (start.clone(), reached)
        })
        .collect()
}

/// A computer NIC is its own vertex; every port of a switch is the one switch vertex.
fn device_vertex(f: &FabricDef, port: &str) -> String {
    if f.computes
        .iter()
        .any(|d| d.ports.iter().any(|p| p.path == port))
    {
        port.to_owned()
    } else {
        device(port).to_owned()
    }
}

fn violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut bad = Vec::new();
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    let leaves = s.planes * LEAVES;
    let spines = s.planes * s.spines_per_plane;
    note(
        f.computes.len() == s.computers(),
        format!("computers {}", f.computes.len()),
    );
    note(
        f.switches.len() == leaves + spines,
        format!("switches {}", f.switches.len()),
    );
    note(
        f.racks.len() == RACKS + leaves + spines,
        format!("racks {}", f.racks.len()),
    );
    note(
        f.panels.len() == RACKS + leaves,
        format!("panels {}", f.panels.len()),
    );
    note(
        f.computes.iter().all(|d| {
            d.num_nics as usize == s.nics
                && d.ports.iter().all(|p| p.direction == PortDirection::Up)
        }),
        "NICs".into(),
    );
    for sw in &f.switches {
        let radix = if sw.tier == "leaf" {
            s.leaf_ports
        } else {
            s.spine_ports
        };
        note(sw.ports.len() == radix, format!("radix of {}", sw.path));
    }
    let want = s.links();
    note(
        f.connections.len() == want.len(),
        format!("connections {}", f.connections.len()),
    );
    let got: BTreeMap<[String; 2], u64> = f
        .connections
        .iter()
        .map(|c| {
            (
                pair(&c.src_path, &c.dst_path),
                c.length_nm.map_or(0, |l| l.nm()),
            )
        })
        .collect();
    for (ends, len) in &want {
        note(
            got.get(ends) == Some(len),
            format!("link {ends:?}: {:?}, want {len}", got.get(ends)),
        );
    }
    note(
        got.len() == f.connections.len(),
        "a link is cabled twice".into(),
    );
    note(
        got.keys().all(|e| want.contains_key(e)),
        "a cable no formula explains".into(),
    );
    // Each port is used at most once.
    let mut used = BTreeSet::new();
    for c in &f.connections {
        note(
            used.insert(c.src_path.clone()) && used.insert(c.dst_path.clone()),
            "port reuse".into(),
        );
    }
    // Placement: nodes stack down from U42, the panel sits at U1, switches at U41/U42, no overlap.
    for c in 0..s.computers() {
        let key = s.node(c, 0).rsplit_once('/').unwrap().0.to_owned();
        let u = f.device_rack_placements.get(&key).map(|p| p.start_u);
        note(
            u == Some(42 - (c % s.computers_per_rack) as u32),
            format!("placement of {key}: {u:?}"),
        );
    }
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
    for r in 0..RACKS {
        let rack = f
            .racks
            .iter()
            .find(|x| x.id.contains(&format!("racks[{r}]/rack")) && x.id.ends_with("/rack"));
        note(
            rack.and_then(|x| x.position_3d)
                .is_some_and(|p| (p.x - 0.6 * r as f64).abs() < 1e-9 && p.z == 0.0),
            format!("position of compute rack {r}"),
        );
    }
    bad
}

/// Hop distances between NICs follow from the formulas: the same leaf is 2 hops, another leaf of
/// the same plane is 4 (every leaf reaches both spines), and another plane is unreachable.
fn hop_violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut bad = Vec::new();
    let dist = nic_distances(f);
    let key = |c: usize, n: usize| s.node(c, n);
    for a in 0..s.computers() {
        for na in 0..s.nics {
            let row = &dist[&key(a, na)];
            for b in 0..s.computers() {
                for nb in 0..s.nics {
                    let want = if (a, na) == (b, nb) {
                        Some(0)
                    } else if na != nb {
                        None
                    } else if a % LEAVES == b % LEAVES {
                        Some(2)
                    } else {
                        Some(4)
                    };
                    if row.get(&key(b, nb)).copied() != want {
                        bad.push(format!(
                            "distance {a}.{na} to {b}.{nb}: {:?}, want {want:?}",
                            row.get(&key(b, nb))
                        ));
                    }
                }
            }
        }
    }
    bad
}

fn compile(s: &Spec) -> crate::phys::PhysicalTestBuild {
    let path = root().join(format!("examples/designs/{}/design.v", s.project));
    crate::phys::build(&path).unwrap_or_else(|e| panic!("native {}: {e:#}", s.project))
}

fn verify(s: &Spec) {
    let native = compile(s);
    let f = &native.fabric;
    let bad = violations(f, s);
    assert!(bad.is_empty(), "{}: {bad:#?}", s.project);
    let bad = hop_violations(f, s);
    assert!(
        bad.is_empty(),
        "{}: {:#?}",
        s.project,
        &bad[..bad.len().min(5)]
    );
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    // Each logical link is patch + trunk + patch (at most) or one uplink cable.
    assert_eq!(
        view.cables.len(),
        s.computers() * s.nics * 3 + s.planes * LEAVES * s.uplinks
    );
    assert!(f.device_geometry.is_empty());
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:#?}");
    // One reachability domain per plane, holding that plane's NIC of every computer.
    assert_eq!(
        f.required_reachability_domains.len(),
        if s.planes > 1 { s.planes } else { 0 }
    );
    for (name, members) in &f.required_reachability_domains {
        let plane: usize = name.trim_start_matches("domain:plane").parse().unwrap();
        let want: BTreeSet<String> = (0..s.computers()).map(|c| s.node(c, plane)).collect();
        assert_eq!(members.iter().cloned().collect::<BTreeSet<_>>(), want);
    }
    native.assert_round_trip();
}

#[test]
fn procurement_fabric_matches_its_parameter_formulas() {
    verify(&PROCUREMENT);
}

#[test]
fn failure_demo_matches_its_parameter_formulas() {
    verify(&FAILURE);
}

/// Deliberately wrong fabrics are reported by the formulas and by the hop analysis.
#[test]
fn wrong_fabrics_are_rejected() {
    for s in [&PROCUREMENT, &FAILURE] {
        let f = compile(s).fabric;
        let rejected = |what: &str, edit: &dyn Fn(&mut FabricDef)| {
            let mut m = f.clone();
            edit(&mut m);
            assert!(
                !violations(&m, s).is_empty() || !hop_violations(&m, s).is_empty(),
                "{}: {what} must be rejected",
                s.project
            );
        };
        rejected("a removed uplink", &|m| {
            m.connections.pop();
        });
        rejected("two swapped host links", &|m| {
            let (a, b) = (
                m.connections[0].dst_path.clone(),
                m.connections[1].dst_path.clone(),
            );
            m.connections[0].dst_path = b;
            m.connections[1].dst_path = a;
        });
        rejected("a wrong cable length", &|m| {
            m.connections[0].length_nm = Some(fabric_model::Length::from_nm(1_000_000_000));
        });
        rejected("a role mutation", &|m| {
            m.computes[0].ports[0].direction = PortDirection::Fabric;
        });
        rejected("a switch missing a port", &|m| {
            m.switches[0].ports.pop();
        });
        // A count-preserving miswire: only the hop analysis sees it if lengths still agree.
        rejected("a leaf's host uplink moved to another leaf", &|m| {
            let i = m
                .connections
                .iter()
                .position(|c| c.src_path.contains("/leaf/p0") || c.dst_path.contains("/leaf/p0"))
                .unwrap();
            let c = &mut m.connections[i];
            for end in [&mut c.src_path, &mut c.dst_path] {
                if end.contains("leaves[0]") {
                    *end = end.replace("leaves[0]", "leaves[1]");
                }
            }
        });
    }
}
