#![cfg(feature = "verilog")]
//! The mixed-height AI and enterprise designs, verified by analysis (RT-ARCH-809): inventory,
//! heights, wiring, cable chains, placement and reachability are formulas of the design's
//! dimensions (racks, large and small computers per rack, leaf racks, uplinks) checked against the
//! product's analyses, and each wrong design must be rejected. No saved expansion is read.
use fabric_model::{CableMedium, FabricDef, PortDirection};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

include!("support/topology_analysis.rs");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The authored dimensions of one mixed-height design.
#[derive(Clone, Copy, Debug)]
struct Spec {
    racks: usize,
    large: usize,
    small: usize,
    /// Leaf racks, the computer-facing ports of each leaf and its uplinks (from `up_first`).
    leaves: usize,
    down: usize,
    uplinks: usize,
    up_first: usize,
    leaf_radix: usize,
    /// Bottom-up start units of the first large and first small computer, and the leaf, leaf panel
    /// and compute panel units, as authored in the constraints.
    large_u: u32,
    small_u: u32,
    leaf_u: u32,
    leaf_panel_u: u32,
    /// The cabling numbers the large computers of a rack before the small ones.
    large_first: bool,
}

const AI: Spec = Spec {
    racks: 4,
    large: 4,
    small: 4,
    leaves: 1,
    down: 32,
    uplinks: 11,
    up_first: 36,
    leaf_radix: 48,
    large_u: 1,
    small_u: 17,
    leaf_u: 40,
    leaf_panel_u: 41,
    large_first: true,
};
const ENTERPRISE: Spec = Spec {
    racks: 4,
    large: 2,
    small: 8,
    leaves: 2,
    down: 20,
    uplinks: 20,
    up_first: 32,
    leaf_radix: 64,
    large_u: 9,
    small_u: 1,
    leaf_u: 41,
    leaf_panel_u: 42,
    large_first: false,
};

impl Spec {
    fn per_rack(&self) -> usize {
        self.large + self.small
    }
    fn computers(&self) -> usize {
        self.racks * self.per_rack()
    }
}

fn rack(r: usize) -> String {
    format!("DC/HALL/rows[0]/row/racks[{r}]/rack")
}
fn node(s: &Spec, r: usize, n: usize, large: bool) -> String {
    let _ = s;
    format!(
        "{}/{}[{n}]/node",
        rack(r),
        if large { "large" } else { "small" }
    )
}
fn leaf_rack(l: usize) -> String {
    format!("DC/HALL/rows[0]/row/leaves[{l}]/rack")
}
const SPINE: &str = "DC/HALL/spine_row/rack/spine";

/// Computers in endpoint order (the order the cabling numbers them): rack by rack.
fn computers(s: &Spec) -> Vec<(usize, String, bool, usize)> {
    let mut out = Vec::new();
    for r in 0..s.racks {
        let mut order: Vec<(bool, usize)> = (0..s.large).map(|n| (true, n)).collect();
        let small: Vec<(bool, usize)> = (0..s.small).map(|n| (false, n)).collect();
        if s.large_first {
            order.extend(small);
        } else {
            order = small.into_iter().chain(order).collect();
        }
        for (i, (large, n)) in order.into_iter().enumerate() {
            out.push((r * s.per_rack() + i, node(s, r, n, large), large, r));
        }
    }
    out
}

/// Every violation of the mixed-height structure the spec requires.
fn violations(f: &FabricDef, s: &Spec) -> Vec<String> {
    let mut bad = Vec::new();
    macro_rules! note {
        ($ok:expr, $what:expr) => {
            if !$ok {
                bad.push($what);
            }
        };
    }
    let list = computers(s);
    // Inventory and heights.
    note!(
        f.computes.len() == s.computers(),
        format!("computers {}", f.computes.len())
    );
    let large = f.computes.iter().filter(|c| c.height_u == Some(4)).count();
    let small = f.computes.iter().filter(|c| c.height_u == Some(1)).count();
    note!(
        large == s.racks * s.large && small == s.racks * s.small,
        format!("heights {large}/{small}")
    );
    note!(
        f.computes
            .iter()
            .all(|c| c.num_nics == 1 && c.num_nvlink_ports == 0 && c.position_3d.is_none()),
        "computer shape".into()
    );
    note!(
        f.computes
            .iter()
            .all(|c| (c.height_u == Some(4)) == c.path.contains("/large[")),
        "height follows the authored large/small role".into()
    );
    let tier = |t: &str| f.switches.iter().filter(|d| d.tier == t).count();
    note!(
        tier("leaf") == s.leaves && tier("spine") == 1 && f.switches.len() == s.leaves + 1,
        "switch counts".into()
    );
    note!(
        f.switches
            .iter()
            .filter(|d| d.tier == "leaf")
            .all(|d| d.ports.len() == s.leaf_radix),
        "leaf radix".into()
    );
    note!(
        f.racks.len() == s.racks + s.leaves + 1,
        format!("racks {}", f.racks.len())
    );
    note!(
        f.panels.len() == s.racks + s.leaves,
        format!("panels {}", f.panels.len())
    );
    bad.extend(role_violations_of(f));
    bad.extend(
        topo::panel_violations(f)
            .into_iter()
            .map(|v| format!("panel: {v}")),
    );
    bad.extend(
        topo::rack_violations(f)
            .into_iter()
            .map(|v| format!("rack: {v}")),
    );
    bad.extend(
        topo::placement_violations(f)
            .into_iter()
            .map(|v| format!("placement: {v}")),
    );
    note!(f.device_geometry.is_empty(), "device geometry".into());

    // Wiring: endpoint `e` (rack-major) goes to leaf `e % leaves`, port `e / leaves`; leaf `l`
    // uplink `k` goes to spine port `l * uplinks + k`.
    let mut want: BTreeMap<(String, String), u64> = BTreeMap::new();
    for (e, path, _, _) in &list {
        want.insert(
            topo::sorted_pair(
                format!("{path}/nic0"),
                format!("{}/leaf/p{}", leaf_rack(e % s.leaves), e / s.leaves),
            ),
            5000,
        );
    }
    for l in 0..s.leaves {
        for k in 0..s.uplinks {
            want.insert(
                topo::sorted_pair(
                    format!("{}/leaf/p{}", leaf_rack(l), s.up_first + k),
                    format!("{SPINE}/p{}", l * s.uplinks + k),
                ),
                6000,
            );
        }
    }
    let mut got: BTreeMap<(String, String), u64> = BTreeMap::new();
    let positions: BTreeSet<u16> = f.connections.iter().map(|c| c.positions).collect();
    note!(positions.len() == 1, format!("positions {positions:?}"));
    note!(
        f.connections.iter().all(|c| c.medium == CableMedium::Fiber),
        "fiber".into()
    );
    for c in &f.connections {
        got.insert(topo::ends(c), c.length_nm.map_or(0, |l| l.nm() / 1_000_000));
    }
    note!(
        got.len() == f.connections.len(),
        "duplicate connection".into()
    );
    note!(
        got == want,
        format!(
            "wiring differs: {} cables vs {} expected",
            got.len(),
            want.len()
        )
    );
    let mut used = BTreeMap::<&str, usize>::new();
    for c in &f.connections {
        *used.entry(&c.src_path).or_default() += 1;
        *used.entry(&c.dst_path).or_default() += 1;
    }
    note!(
        used.values().all(|n| *n == 1),
        "a port is cabled twice".into()
    );

    // Placement: the authored units of computers, leaves and panels.
    let placed = |p: &str| {
        f.device_rack_placements
            .get(p)
            .map(|x| (x.rack_path.clone(), x.start_u, x.height_u))
    };
    for (_, path, is_large, r) in &list {
        let slot: u32 = path
            .rsplit_once("[")
            .unwrap()
            .1
            .split(']')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let (start, height) = if *is_large {
            (s.large_u + 4 * slot, 4)
        } else {
            (s.small_u + slot, 1)
        };
        note!(
            placed(path) == Some((rack(*r), start, height)),
            format!("placement of {path}: {:?}", placed(path))
        );
    }
    for l in 0..s.leaves {
        let leaf = format!("{}/leaf", leaf_rack(l));
        note!(
            placed(&leaf) == Some((leaf_rack(l), s.leaf_u, 1)),
            format!("leaf {l}")
        );
        let panel = format!("{}/panel", leaf_rack(l));
        note!(
            placed(&panel).map(|p| (p.0, p.1)) == Some((leaf_rack(l), s.leaf_panel_u)),
            format!("leaf panel {l}")
        );
    }
    note!(
        placed(SPINE) == Some(("DC/HALL/spine_row/rack".into(), 42, 1)),
        "spine placement".into()
    );
    for r in 0..s.racks {
        let panel = format!("{}/panel", rack(r));
        note!(
            placed(&panel).map(|p| (p.0, p.1)) == Some((rack(r), 40)),
            format!("compute panel {r}")
        );
    }
    let position = |id: &str| {
        f.racks
            .iter()
            .find(|x| x.id == id)
            .and_then(|x| x.position_3d)
            .map(|p| {
                [
                    (p.x * 1000.0).round() as i64,
                    (p.y * 1000.0).round() as i64,
                    (p.z * 1000.0).round() as i64,
                ]
            })
    };
    for r in 0..s.racks {
        note!(
            position(&rack(r)) == Some([(r * 600) as i64, 0, 0]),
            format!("rack {r} position")
        );
    }
    for l in 0..s.leaves {
        note!(
            position(&leaf_rack(l)) == Some([((s.racks + l) * 600) as i64, 0, 0]),
            format!("leaf rack {l} position")
        );
    }
    note!(
        position("DC/HALL/spine_row/rack") == Some([0, 0, 2400]),
        "spine rack position".into()
    );

    // Reachability domain: one fabric domain of every computer's NIC.
    let domain: BTreeSet<String> = list.iter().map(|(_, p, ..)| format!("{p}/nic0")).collect();
    note!(
        f.required_reachability_domains.len() == 1
            && f.required_reachability_domains
                .values()
                .next()
                .map(|m| m.iter().cloned().collect::<BTreeSet<_>>())
                == Some(domain),
        "reachability domain".into()
    );
    note!(
        f.internal_topology
            .as_ref()
            .is_none_or(|i| i.instances.is_empty()),
        "no internal topology".into()
    );

    let view = match fabric_engine::materialization::materialize(f, Default::default()) {
        Ok(view) => view,
        Err(error) => {
            bad.push(format!("materialization: {error}"));
            return bad;
        }
    };
    let (chain_bad, _faces) = topo::chain_analysis(f, &view);
    bad.extend(chain_bad.into_iter().map(|v| format!("chain: {v}")));
    note!(
        fabric_trust::validate_materialized(f, &view).is_empty(),
        "validate_materialized".into()
    );
    // Installed optics: one per device port.
    bad.extend(
        topo::transceiver_violations(f)
            .into_iter()
            .map(|v| format!("optics: {v}")),
    );

    // The product graph's distances between computers agree with the formula graph.
    if bad.is_empty() {
        let hosts: Vec<String> = list.iter().map(|(_, p, ..)| format!("{p}/nic0")).collect();
        let names: Vec<String> = list.iter().map(|(_, p, ..)| p.clone()).collect();
        let mut edges = Vec::new();
        for (e, path, ..) in &list {
            edges.push((path.clone(), format!("{}/leaf", leaf_rack(e % s.leaves))));
        }
        for l in 0..s.leaves {
            edges.push((format!("{}/leaf", leaf_rack(l)), SPINE.to_owned()));
        }
        let hops = topo::device_hops(&names, &edges);
        bad.extend(topo::distance_violations(f, &hosts, &hops));
    }
    bad
}

fn role_violations_of(f: &FabricDef) -> Vec<String> {
    topo::role_violations(f)
        .into_iter()
        .map(|v| format!("role: {v}"))
        .collect()
}

/// Deliberately wrong designs: every one must be flagged by `violations`.
fn mutations_are_rejected(good: &FabricDef, s: &Spec) {
    let reject = |what: &str, change: &dyn Fn(&mut FabricDef)| {
        let mut wrong = good.clone();
        change(&mut wrong);
        assert!(!violations(&wrong, s).is_empty(), "{what} must be rejected");
    };
    let host = good
        .connections
        .iter()
        .position(|c| c.src_path.contains("/nic") || c.dst_path.contains("/nic"))
        .unwrap();
    let uplink = good
        .connections
        .iter()
        .position(|c| c.src_path.contains("/spine/") || c.dst_path.contains("/spine/"))
        .unwrap();
    reject("removed computer link", &|f| {
        f.connections.remove(host);
    });
    reject("removed uplink", &|f| {
        f.connections.remove(uplink);
    });
    let hosts: Vec<usize> = (0..good.connections.len())
        .filter(|i| {
            good.connections[*i].src_path.contains("/nic")
                || good.connections[*i].dst_path.contains("/nic")
        })
        .collect();
    reject("swapped computer links", &|f| {
        let (a, b) = (hosts[0], hosts[hosts.len() - 1]);
        let leaf = |c: &fabric_model::ConnectionDef| {
            [&c.src_path, &c.dst_path]
                .into_iter()
                .find(|p| p.contains("/leaf/"))
                .unwrap()
                .clone()
        };
        let (x, y) = (leaf(&f.connections[a]), leaf(&f.connections[b]));
        assert_ne!(x, y);
        for (i, to) in [(a, y), (b, x)] {
            let c = &mut f.connections[i];
            if c.src_path.contains("/leaf/") {
                c.src_path = to;
            } else {
                c.dst_path = to;
            }
        }
    });
    reject("broken cable chain", &|f| {
        f.connections[host].segment_cable_ids.pop();
    });
    reject("wrong cable length", &|f| {
        f.connections[uplink].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    });
    reject("wrong computer port role", &|f| {
        f.computes[0].ports[0].direction = PortDirection::Fabric;
    });
    reject("a large computer recorded at 1U", &|f| {
        f.computes
            .iter_mut()
            .find(|c| c.height_u == Some(4))
            .unwrap()
            .height_u = Some(1);
    });
    reject("a leaf short of a port", &|f| {
        f.switches
            .iter_mut()
            .find(|d| d.tier == "leaf")
            .unwrap()
            .ports
            .pop();
    });
    reject("missing installed optic", &|f| {
        f.transceivers.pop();
    });
    reject("domain missing a member", &|f| {
        f.required_reachability_domains
            .values_mut()
            .next()
            .unwrap()
            .pop();
    });
    reject("wrong rack unit", &|f| {
        let key = f.computes[0].path.clone();
        f.device_rack_placements.get_mut(&key).unwrap().start_u += 1;
    });
    reject("overlapping rack units", &|f| {
        let c = f.computes[0].path.clone();
        let start = f.device_rack_placements[&c].start_u;
        let rack = f.device_rack_placements[&c].rack_path.clone();
        let other = f
            .device_rack_placements
            .iter()
            .find(|(k, p)| **k != c && p.rack_path == rack && k.contains("/small["))
            .unwrap()
            .0
            .clone();
        f.device_rack_placements.get_mut(&other).unwrap().start_u = start;
    });
    // Wrong arity: the design against another population.
    for wrong in [
        Spec {
            racks: s.racks + 1,
            ..*s
        },
        Spec {
            large: s.large + 1,
            ..*s
        },
        Spec {
            small: s.small + 1,
            ..*s
        },
        Spec {
            leaves: s.leaves + 1,
            ..*s
        },
        Spec {
            uplinks: s.uplinks - 1,
            ..*s
        },
    ] {
        assert!(
            !violations(good, &wrong).is_empty(),
            "wrong dimensions {wrong:?} must be rejected"
        );
    }
}

fn check(project: &str, spec: &Spec) {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let entry = root().join(format!("examples/designs/{project}/design.v"));
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|e| panic!("mixed-height design must compile: {e:#}"));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let f = &fabric;
    assert_eq!(violations(f, spec), Vec::<String>::new());
    mutations_are_rejected(f, spec);
    let replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(&entry, replay.path(), ConstraintMode::Strict, &built.seal)
            .unwrap(),
        built.seal
    );
}

#[test]
fn mixed_height_ai_satisfies_its_parameter_derived_structure() {
    check("mixed-height-ai", &AI);
}

#[test]
fn mixed_height_enterprise_satisfies_its_parameter_derived_structure() {
    check("mixed-height-enterprise", &ENTERPRISE);
}
