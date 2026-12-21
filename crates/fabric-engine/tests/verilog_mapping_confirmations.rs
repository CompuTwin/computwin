#![cfg(feature = "verilog")]
//! RT-ARCH-381 / RT-ARCH-809: the power-capped 200 MW `examples/designs/datacenter` project at
//! small COMPUTE_RACKS is verified by the leaf and cap arithmetic of its own parameters (8
//! computers per rack, one leaf per 8 racks, 64 ports per leaf, cap = racks x rack power), not by
//! a saved expansion. The full 181-rack default is never expanded here.
use std::collections::BTreeMap;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[derive(Debug)]
struct Facts {
    computes: usize,
    switches: usize,
    racks: usize,
    panels: usize,
    connections: usize,
    lengths_cm: BTreeMap<u32, usize>,
    strands: BTreeMap<u16, usize>,
    nics: usize,
}

fn facts(f: &fabric_model::FabricDef) -> Facts {
    let mut lengths_cm = BTreeMap::new();
    let mut strands = BTreeMap::new();
    for c in f.connections.iter().filter(|c| c.positions != 1) {
        *lengths_cm
            .entry(
                u32::try_from(
                    c.length_nm
                        .unwrap()
                        .whole(fabric_model::LengthUnit::Centimeters)
                        .unwrap(),
                )
                .unwrap(),
            )
            .or_insert(0) += 1;
        *strands.entry(c.positions).or_insert(0) += 1;
    }
    Facts {
        computes: f.computes.len(),
        switches: f.switches.len(),
        racks: f.racks.len(),
        panels: f.panels.len(),
        connections: f.connections.iter().filter(|c| c.positions != 1).count(),
        lengths_cm,
        strands,
        nics: f.computes.iter().map(|c| c.num_nics as usize).sum(),
    }
}

fn native(racks: usize) -> Facts {
    native_capped(racks, None).unwrap()
}

/// Build the datacenter at `racks` compute racks; `cap_mw` replaces the project's power cap
/// (milliwatts) in its Tcl.
fn native_capped(racks: usize, cap_mw: Option<u64>) -> Result<Facts, String> {
    let source = root().join("examples/designs/datacenter");
    let dir = tempfile::tempdir().unwrap();
    for file in [
        "design.v",
        "design.json",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        std::fs::copy(source.join(file), dir.path().join(file)).unwrap();
    }
    std::fs::create_dir(dir.path().join("library")).unwrap();
    for (from, to) in [
        ("rotated_balanced.v", "rotated_balanced.v"),
        ("exact_packing.vh", "exact_packing.vh"),
    ] {
        std::fs::copy(
            root().join("libraries/topologies").join(from),
            dir.path().join("library").join(to),
        )
        .unwrap();
    }
    let path = dir.path().join("design.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    value["library_dirs"] = serde_json::json!(["library"]);
    value["include_dirs"] = serde_json::json!(["library"]);
    value["parameters"] = serde_json::json!({"COMPUTE_RACKS": racks});
    std::fs::write(&path, value.to_string()).unwrap();
    if let Some(cap) = cap_mw {
        let tcl = dir.path().join("constraints.tcl");
        let text = std::fs::read_to_string(&tcl).unwrap();
        assert!(text.contains("200000000000"));
        std::fs::write(tcl, text.replace("200000000000", &cap.to_string())).unwrap();
    }
    let model = crate::phys::build(&dir.path().join("design.v")).map_err(|e| format!("{e:#}"))?;
    Ok(facts(&model.fabric))
}

/// Authored parameters of `examples/designs/datacenter`, read from its sources: computers per
/// compute rack, NICs (planes) per computer, endpoint ports per leaf, uplink ports per leaf,
/// computers per leaf rack, cable segments of a computer-to-leaf trunk, and cable lengths.
const COMPUTERS_PER_RACK: usize = 8;
const PLANES: usize = 2;
const LEAF_PORTS: usize = 64;
/// `dc_leaf_plane` owns one leaf per 8 compute racks (`LEAVES=(RACKS+7)/8`).
const RACKS_PER_LEAF: usize = 8;
/// Rack patch (1000 mm) + trunk (3000 mm) + leaf-rack patch (1000 mm), merged into one cable.
const TRUNK_CM: u32 = (1000 + 3000 + 1000) / 10;
const UPLINK_CM: u32 = 6000 / 10;

/// Counts the design must have at `racks` compute racks: a formula of the authored parameters.
fn expected(racks: usize, strands: u16) -> Facts {
    let leaves = racks.div_ceil(RACKS_PER_LEAF);
    let computes = racks * COMPUTERS_PER_RACK;
    let trunks = computes * PLANES;
    let uplinks = PLANES * leaves * LEAF_PORTS;
    Facts {
        computes,
        nics: computes * PLANES,
        // One switching unit per compute rack, plus a leaf and a spine per plane per leaf.
        switches: racks + PLANES * 2 * leaves,
        // Compute racks, then leaf and spine racks of every plane.
        racks: racks + PLANES * 2 * leaves,
        // A panel per compute rack and per leaf rack.
        panels: racks + PLANES * leaves,
        connections: trunks + uplinks,
        lengths_cm: BTreeMap::from([(TRUNK_CM, trunks), (UPLINK_CM, uplinks)]),
        strands: BTreeMap::from([(strands, trunks + uplinks)]),
    }
}

fn assert_same(a: &Facts, b: &Facts, what: &str) {
    assert_eq!(a.computes, b.computes, "{what} computes");
    assert_eq!(a.nics, b.nics, "{what} nics");
    assert_eq!(a.switches, b.switches, "{what} switches");
    assert_eq!(a.racks, b.racks, "{what} racks");
    assert_eq!(a.panels, b.panels, "{what} panels");
    assert_eq!(a.connections, b.connections, "{what} connections");
    assert_eq!(a.lengths_cm, b.lengths_cm, "{what} cable lengths");
    assert_eq!(a.strands, b.strands, "{what} strands");
}

/// Positions of the fibre specification (an input).
fn fibre_positions() -> u16 {
    let doc: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root().join("examples/designs/datacenter/specifications.json")).unwrap(),
    )
    .unwrap();
    let fibre = doc["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "datacenter.fiber.v1")
        .unwrap();
    fibre["cable"]["positions"]["literal"].as_u64().unwrap() as u16
}

/// Power of one compute rack in milliwatts, from its specification (an input).
fn rack_milliwatts() -> u64 {
    let doc: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root().join("examples/designs/datacenter/specifications.json")).unwrap(),
    )
    .unwrap();
    let rack = doc["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "datacenter.compute_rack.v1")
        .unwrap();
    rack["facts"]["power"]["value"]["literal"].as_u64().unwrap()
}

#[test]
fn datacenter_counts_follow_the_leaf_arithmetic() {
    // 8 racks fill one 64-NIC leaf per plane; 24 racks fill a whole row; 2 and 3 leave a leaf
    // partly populated. Intra-rack NVLink (one position) is an internal link, so only
    // inter-device fibre is counted.
    let strands = fibre_positions();
    for racks in [2usize, 3, 8, 24] {
        let n = native(racks);
        assert_eq!(n.computes, racks * 8);
        assert_same(&expected(racks, strands), &n, &format!("{racks} racks"));
        // A wrong formula (one more rack) must not match the built model.
        let wrong = expected(racks + 1, strands);
        assert_ne!(
            (wrong.computes, wrong.connections, wrong.lengths_cm.clone()),
            (n.computes, n.connections, n.lengths_cm.clone()),
            "a miscounted population must be rejected"
        );
    }
}

#[test]
fn every_leaf_wires_all_its_uplinks_whatever_its_population() {
    // Recorded design behaviour (RT-ARCH-381): each leaf wires all 64 uplink ports in both planes,
    // so uplinks depend on the leaf count only; the host trunks follow the population.
    let (two, eight) = (native(2), native(8));
    let uplinks = |f: &Facts| f.lengths_cm[&UPLINK_CM];
    assert_eq!(uplinks(&two), PLANES * LEAF_PORTS);
    assert_eq!(uplinks(&two), uplinks(&eight));
    assert_eq!(two.lengths_cm[&TRUNK_CM] * 4, eight.lengths_cm[&TRUNK_CM]);
    assert_eq!(two.connections, 32 + 128);
}

#[test]
fn power_cap_arithmetic_bounds_the_rack_population() {
    // The cap is checked by the project's own Tcl: `racks x rack power` must not exceed it, so a
    // cap admits floor(cap / rack power) racks and no more.
    let power = rack_milliwatts();
    let strands = fibre_positions();
    let mut populations = Vec::new();
    for cap in [2 * power + power / 1000, 3 * power] {
        let fit = (cap / power) as usize;
        let built = native_capped(fit, Some(cap)).unwrap_or_else(|e| panic!("{fit} racks: {e}"));
        assert_same(
            &expected(fit, strands),
            &built,
            &format!("{fit} racks under {cap} mW"),
        );
        let error =
            native_capped(fit + 1, Some(cap)).expect_err("one rack over the cap must reject");
        assert!(
            error.contains("exceeding") && error.contains(&((fit as u64 + 1) * power).to_string()),
            "wrong rejection: {error}"
        );
        // One milliwatt under the exact power of `fit` racks no longer admits them.
        let tight = native_capped(fit, Some(fit as u64 * power - 1)).expect_err("cap below demand");
        assert!(tight.contains("exceeding"), "{tight}");
        populations.push(built.computes);
    }
    // The cap mutation changes the population exactly as the formula says.
    assert_eq!(
        populations,
        [2 * COMPUTERS_PER_RACK, 3 * COMPUTERS_PER_RACK]
    );
    assert_ne!(populations[0], populations[1], "count mutation must reject");
}
