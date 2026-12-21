#![cfg(feature = "verilog")]
//! Custom wiring patterns (per-NIC plane pairing and MPO8 direct), verified by analysis
//! (RT-ARCH-809). Counts, host attachment, uplink ports, cable lengths and cable plant are
//! formulas of the HDL parameters (`libraries/devices/wiring_patterns.v`), checked with the shared
//! tier analysis and the product's validation; wrong designs are rejected. No saved expansion is
//! read. The as-authored custom pairing is shown to violate the plane property and is rejected
//! by the isolation obligation.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::{fs, path::PathBuf};

#[path = "support/tier_wiring.rs"]
mod tier_wiring;
use tier_wiring::Expect;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn index_after(path: &str, marker: &str) -> usize {
    path.split(marker)
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

/// Custom pairing: 8 hosts (2 racks of 4), 2 NICs each, 2 planes of 2 leaf racks, one spine per
/// plane. Host `g` (`g = rack * 4 + node`) NIC `n`.
mod custom {
    pub const HOSTS: usize = 8;
    pub const NICS: usize = 2;
    pub const PLANES: usize = 2;
    pub const LEAVES_PER_PLANE: usize = 2;
    pub const UPLINKS_PER_LEAF: usize = 4;
    pub const LEAF_RADIX: usize = 16;
    pub const HOST_MM: u64 = 3000 + 2 * 1000;
    pub const UPLINK_MM: u64 = 12000;
    pub const LEAF_BASE: usize = LEAF_RADIX / 2;
}

fn host_nic(port: &str) -> (usize, usize) {
    let g = index_after(port, "/racks[") * 4 + index_after(port, "/nodes[");
    let n: usize = port.rsplit("/nic").next().unwrap().parse().unwrap();
    (g, n)
}
fn leaf_coords(leaf: &str) -> (usize, usize) {
    (
        index_after(leaf, "/planes["),
        index_after(leaf, "/leaf_racks["),
    )
}

/// Corrected pairing: NIC `n` of every host reaches plane `n`, on leaf rack `g % 2`.
fn corrected_rule(port: &str, leaf: &str) -> bool {
    let (g, n) = host_nic(port);
    leaf_coords(leaf) == (n, g % custom::LEAVES_PER_PLANE)
}
/// As authored (pairing not per NIC): host `g` reaches plane `g % 2` on both NICs, NIC `n` on
/// leaf rack `n`, so a host's NICs share one plane.
fn authored_rule(port: &str, leaf: &str) -> bool {
    let (g, n) = host_nic(port);
    leaf_coords(leaf) == (g % custom::PLANES, n)
}

fn custom_spine(p: usize) -> String {
    format!("DC/HALL/rows[0]/row/planes[{p}]/plane/leaf_racks[0]/rack/leaf").replace(
        &format!("rows[0]/row/planes[{p}]/plane/leaf_racks[0]/rack/leaf"),
        &format!("planes[{p}]/plane/spine_row/racks[0]/rack/spine"),
    )
}

/// Plane `p` leaf rack `l` uplink `k` (leaf port `LEAF_BASE + k`) goes to plane `p`'s spine port
/// `l * UPLINKS_PER_LEAF + k`.
fn custom_uplinks(f: &fabric_model::FabricDef) -> Vec<String> {
    let have: std::collections::BTreeSet<(String, String)> = f
        .connections
        .iter()
        .map(|c| {
            let mut e = [c.src_path.clone(), c.dst_path.clone()];
            e.sort();
            let [a, b] = e;
            (a, b)
        })
        .collect();
    let mut bad = Vec::new();
    for p in 0..custom::PLANES {
        for l in 0..custom::LEAVES_PER_PLANE {
            for k in 0..custom::UPLINKS_PER_LEAF {
                let a = format!(
                    "DC/HALL/rows[0]/row/planes[{p}]/plane/leaf_racks[{l}]/rack/leaf/p{}",
                    custom::LEAF_BASE + k
                );
                let b = format!("{}/p{}", custom_spine(p), l * custom::UPLINKS_PER_LEAF + k);
                let pair = if a <= b { (a, b) } else { (b, a) };
                if !have.contains(&pair) {
                    bad.push(format!("missing uplink {pair:?}"));
                    return bad;
                }
            }
        }
    }
    bad
}

/// `skip_reachability`: the as-authored planes are disjoint, so NIC 0 of two hosts need not meet.
fn custom_expect(rule: Option<fn(&str, &str) -> bool>, skip_reachability: bool) -> Expect {
    let leaves = custom::PLANES * custom::LEAVES_PER_PLANE;
    let host_links = custom::HOSTS * custom::NICS;
    let uplinks = leaves * custom::UPLINKS_PER_LEAF;
    Expect {
        hosts: custom::HOSTS,
        switches: BTreeMap::from([("leaf", leaves), ("spine", custom::PLANES)]),
        links: BTreeMap::from([(("host", "leaf"), host_links), (("leaf", "spine"), uplinks)]),
        degree: BTreeMap::from([
            (("host", "leaf"), custom::NICS),
            (("leaf", "host"), host_links / leaves),
            (("leaf", "spine"), custom::UPLINKS_PER_LEAF),
            (("spine", "leaf"), uplinks / custom::PLANES),
        ]),
        radix: BTreeMap::from([("leaf", custom::LEAF_RADIX), ("spine", 16)]),
        positions: Some(2),
        length_mm: BTreeMap::from([
            (("host", "leaf"), custom::HOST_MM),
            (("leaf", "spine"), custom::UPLINK_MM),
        ]),
        panels: Some(2 + leaves),
        host_rule: rule,
        skip_reachability,
        host_direction: Some(fabric_model::PortDirection::Up),
        ..Default::default()
    }
}

fn check_plant(f: &fabric_model::FabricDef, hosts_links: usize, uplinks: usize, racks: usize) {
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    // Host links are patch + trunk + patch; uplinks are direct; two connectors per cable.
    let cables = 3 * hosts_links + uplinks;
    assert_eq!(view.cables.len(), cables);
    assert_eq!(f.connectors.len(), 2 * cables);
    assert_eq!(f.racks.len(), racks);
    assert!(f.device_geometry.is_empty());
    assert!(f
        .computes
        .iter()
        .all(|c| c.part.is_none() && c.position_3d.is_none()));
    assert!(fabric_trust::validate_materialized(f, &view).is_empty());
}

fn round_trip(compiled: &crate::phys::PhysicalTestBuild) {
    compiled.assert_round_trip();
}

#[test]
fn corrected_custom_pairing_satisfies_the_per_nic_plane_property() {
    let directory = copied("custom-pairing", true);
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    let f = &compiled.fabric;
    let mut expect = custom_expect(Some(corrected_rule), false);
    // Plane `p` has two leaf racks and one spine; the spine of plane p is reached only from it.
    expect.full_bipartite = BTreeMap::new();
    tier_wiring::assert_verified_with("custom pairing", &compiled.stored, &expect, &custom_uplinks);
    // The as-authored rule must reject this (corrected) wiring: the property is not vacuous.
    assert!(f
        .connections
        .iter()
        .filter(|c| c.src_path.contains("/nic") || c.dst_path.contains("/nic"))
        .any(|c| {
            let (host, leaf) = if c.src_path.contains("/nic") {
                (&c.src_path, &c.dst_path)
            } else {
                (&c.dst_path, &c.src_path)
            };
            !authored_rule(host, leaf.rsplit_once('/').unwrap().0)
        }));
    let leaves = custom::PLANES * custom::LEAVES_PER_PLANE;
    check_plant(
        f,
        custom::HOSTS * custom::NICS,
        leaves * custom::UPLINKS_PER_LEAF,
        2 + leaves + 2,
    );
    round_trip(&compiled);
}

#[test]
fn original_custom_pairing_is_rejected_as_pair_below_min_and_its_control_is_not() {
    // RT-ARCH-742 slice B: the contract requires every pair of computers connected in at least
    // one plane (RT_CONTRACT_MIN_PLANES 1). The authored wiring puts both NICs of a computer in
    // its parity plane, so two computers of different parity share no plane: the old
    // every-destination-reaches-every-plane coverage, as a contract fact.
    let directory = copied("custom-pairing", false);
    let error = crate::phys::build(&directory.path().join("design.v"))
        .err()
        .expect("the original wiring must be rejected");
    let error = format!("{error:#}");
    assert!(
        error.contains("plane contract independent_planes"),
        "{error}"
    );
    assert!(error.contains("pair_below_min: "), "{error}");
    assert!(
        error.contains("is connected in 0 of 2 planes, below min_planes 1"),
        "{error}"
    );
    // Positive twin: the corrected example, whose computers each reach both planes, passes the
    // same clause and records that every pair is connected in both planes (so it keeps one plane
    // after losing the other).
    let corrected = copied("custom-pairing", true);
    let twin = crate::phys::build(&corrected.path().join("design.v")).unwrap();
    let twin_iso = twin.isolation_constraints();
    let record = &twin_iso.contracts[0];
    assert_eq!(record.contract, "independent_planes");
    assert_eq!(record.min_planes, Some(1));
    assert_eq!(record.min_connected, 2);
    // The control removes only the minimum-planes clause.
    let constraints = directory.path().join("constraints.tcl");
    let text = fs::read_to_string(&constraints).unwrap();
    let relaxed = text.replace("; set_property RT_CONTRACT_MIN_PLANES 1 $iso_c", "");
    assert_ne!(text, relaxed);
    fs::write(&constraints, relaxed).unwrap();
    let compiled = crate::phys::build(&directory.path().join("design.v"))
        .unwrap_or_else(|e| panic!("custom pairing control must compile: {e:#}"));
    assert!(compiled.isolation_constraints().findings.is_empty());
    assert!(compiled.constraints().obligations.iter().any(|o| {
        o.target == "independent_planes"
            && o.property == fabric_verilog::constraints::ConstraintProperty::ContractPlanes
    }));
    let f = &compiled.fabric;
    // The authored wiring is exactly the formula: a host's NICs share
    // one plane (plane g % 2), so the per-NIC plane property is violated.
    tier_wiring::assert_verified_with(
        "custom pairing as authored",
        &compiled.stored,
        &custom_expect(Some(authored_rule), true),
        &custom_uplinks,
    );
    assert!(f
        .connections
        .iter()
        .filter(|c| c.src_path.contains("/nic") || c.dst_path.contains("/nic"))
        .any(|c| {
            let (host, leaf) = if c.src_path.contains("/nic") {
                (&c.src_path, &c.dst_path)
            } else {
                (&c.dst_path, &c.src_path)
            };
            !corrected_rule(host, leaf.rsplit_once('/').unwrap().0)
        }));
    let leaves = custom::PLANES * custom::LEAVES_PER_PLANE;
    check_plant(
        f,
        custom::HOSTS * custom::NICS,
        leaves * custom::UPLINKS_PER_LEAF,
        2 + leaves + 2,
    );
    round_trip(&compiled);
}

/// MPO8 direct: 16 hosts (4 racks of 4), two 24-port leaves, one 32-port spine, 8-position
/// trunks. Host `c = rack * 4 + node` attaches to leaf `c % 2`; leaf `l` uplink `k` (port 12 + k)
/// goes to spine port `l * 8 + k`.
#[test]
fn mpo8_satisfies_its_parameter_derived_structure() {
    const HOSTS: usize = 16;
    const LEAVES: usize = 2;
    const UPLINKS: usize = 8;
    fn rule(port: &str, leaf: &str) -> bool {
        let c = index_after(port, "/racks[") * 4 + index_after(port, "/nodes[");
        leaf.contains(&format!("/leaf_racks[{}]/", c % LEAVES))
    }
    let directory = copied("mpo8-direct", true);
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    let f = &compiled.fabric;
    let uplink_formula = |f: &fabric_model::FabricDef| -> Vec<String> {
        let have: std::collections::BTreeSet<(String, String)> = f
            .connections
            .iter()
            .map(|c| {
                let mut e = [c.src_path.clone(), c.dst_path.clone()];
                e.sort();
                let [a, b] = e;
                (a, b)
            })
            .collect();
        let mut bad = Vec::new();
        for l in 0..LEAVES {
            for k in 0..UPLINKS {
                let a = format!("DC/HALL/rows[0]/row/leaf_racks[{l}]/rack/leaf/p{}", 12 + k);
                let b = format!("DC/HALL/spine_row/racks[0]/rack/spine/p{}", l * UPLINKS + k);
                let pair = if a <= b { (a, b) } else { (b, a) };
                if !have.contains(&pair) {
                    bad.push(format!("missing uplink {pair:?}"));
                    return bad;
                }
            }
        }
        bad
    };
    let expect = Expect {
        hosts: HOSTS,
        switches: BTreeMap::from([("leaf", LEAVES), ("spine", 1)]),
        links: BTreeMap::from([
            (("host", "leaf"), HOSTS),
            (("leaf", "spine"), LEAVES * UPLINKS),
        ]),
        degree: BTreeMap::from([
            (("host", "leaf"), 1),
            (("leaf", "host"), HOSTS / LEAVES),
            (("leaf", "spine"), UPLINKS),
            (("spine", "leaf"), LEAVES * UPLINKS),
        ]),
        full_bipartite: BTreeMap::from([(("leaf", "spine"), UPLINKS)]),
        radix: BTreeMap::from([("leaf", 24), ("spine", 32)]),
        positions: Some(8),
        length_mm: BTreeMap::from([
            (("host", "leaf"), 1500 + 2 * 1000),
            (("leaf", "spine"), 10000),
        ]),
        panels: Some(4 + LEAVES),
        host_rule: Some(rule),
        ..Default::default()
    };
    tier_wiring::assert_verified_with("mpo8-direct", &compiled.stored, &expect, &uplink_formula);
    check_plant(f, HOSTS, LEAVES * UPLINKS, 4 + LEAVES + 1);
    round_trip(&compiled);
}

fn copied(project: &str, corrected: bool) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let path = root().join(if corrected {
        format!("examples/designs/{project}")
    } else {
        "tests/fixtures/verilog/custom-pairing-hosts-in-one-plane".into()
    });
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(path.join(file), directory.path().join(file)).unwrap();
    }
    fs::create_dir(directory.path().join("lib")).unwrap();
    for file in [
        "libraries/devices/wiring_patterns.v",
        "libraries/topologies/edge_enterprise.v",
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
    fs::copy(
        root().join(format!("specifications/configured/{project}.json")),
        directory.path().join("specifications.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(path.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["specifications"] = json!(["specifications.json"]);
    fs::write(
        directory.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    directory
}
