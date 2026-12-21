#![cfg(feature = "verilog")]
//! The rack-elevation onboarding hall (`examples/designs/onboarding-rack-elevation`) is verified
//! by analysis, not by comparison with a saved expansion (RT-ARCH-809).
//!
//! The hall is written below as formulas of its parameters. A row has 4 compute racks of 4
//! eight-GPU computers; computer `c` (rack `c / 4`) patches NIC `p` 1 m to rack panel face
//! `p * 4 + rank`, where `rank` is the position of the computer's peer label `rack * 4 + node`
//! among the rack's four labels ordered as text; the straight-through back face runs a 16 m trunk
//! to the row's plane-`p` leaf panel, whose faces are ordered the same way over leaf ports
//! `0..16`, and a 1 m patch reaches leaf port `c`. Leaf uplink `k` runs 24 m to spine port
//! `row * 16 + k`. Inside each rack the NVLink switch has one port per GPU. The built model is
//! checked against those formulas, the specification's panel declarations, the product's physical
//! route tracer, port-level plane isolation, `validate_materialized` and the persistence round
//! trip, and the same checks are shown to reject deliberately wrong halls.
#[path = "support/onboarding_analysis.rs"]
mod oa;
use oa::{lexical_rank, Expected, NvRack};
use serde_json::Value;
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const PLANES: usize = 4;
const RACKS_PER_ROW: usize = 4;
const NODES_PER_RACK: usize = 4;
const COMPUTERS_PER_ROW: usize = RACKS_PER_ROW * NODES_PER_RACK;
const GPUS: usize = 8;
const RADIX: usize = 64;
const UPLINK_BASE: usize = 32;
const UPLINKS: usize = 16;
const NVLINK_PORTS: usize = NODES_PER_RACK * GPUS;
const PATCH_MM: u64 = 1000;
const TRUNK_MM: u64 = 16000;
const UPLINK_MM: u64 = 24000;
const FILES: [&str; 3] = [
    "onboarding.json",
    "onboarding-panels.json",
    "onboarding-elevation.json",
];

fn compute_rack(r: usize, k: usize) -> String {
    format!("DC/HALL/rows[{r}]/row/racks[{k}]/rack")
}
fn node(r: usize, c: usize) -> String {
    format!(
        "{}/nodes[{}]/node",
        compute_rack(r, c / NODES_PER_RACK),
        c % NODES_PER_RACK
    )
}
fn leaf_rack(r: usize, p: usize) -> String {
    format!("DC/HALL/rows[{r}]/row/planes[{p}]/plane/rack")
}
fn spine_rack(p: usize) -> String {
    format!("DC/HALL/planes[{p}]/plane/row/rack")
}

fn expected(rows: usize) -> (Expected, Vec<NvRack>) {
    let mut e = Expected::for_device(&FILES, "configured.onboarding.elevation.leaf.v1");
    let unit = |kind: &str| {
        oa::spec_rack_units(
            &FILES,
            &format!("configured.onboarding.elevation.{kind}.v1"),
        )
    };
    let (node_u, switching_u, leaf_u, spine_u) = (
        unit("computer"),
        unit("nvswitch"),
        unit("leaf"),
        unit("spine"),
    );
    let top = 42;
    let mut nv = Vec::new();
    for r in 0..rows {
        let row = format!("DC/HALL/rows[{r}]/row");
        for k in 0..RACKS_PER_ROW {
            let rack = compute_rack(r, k);
            e.rack(&rack, &row, (k * 600) as i64, (r * 2400) as i64);
            // From the top: the computers, then the NVLink switch and the panel above it.
            let panel_u = 37;
            e.panel(
                &format!("{rack}/panel"),
                &rack,
                "configured.onboarding.panels.panel16.v1",
                panel_u,
            );
            let switching = format!("{rack}/switching");
            e.switch(&switching, "nvlink", NVLINK_PORTS as u32, switching_u);
            e.place(&switching, &rack, panel_u + 1, switching_u);
            let mut nodes = Vec::new();
            for n in 0..NODES_PER_RACK {
                let path = format!("{rack}/nodes[{n}]/node");
                e.compute(&path, PLANES as u32, GPUS as u32, node_u);
                e.place(&path, &rack, top + 1 - node_u * (n as u32 + 1), node_u);
                nodes.push(path);
            }
            nv.push(NvRack {
                rack: rack.clone(),
                nodes,
                switch: switching,
            });
        }
        for p in 0..PLANES {
            let rack = leaf_rack(r, p);
            e.rack(
                &rack,
                &row,
                ((RACKS_PER_ROW + p) * 600) as i64,
                (r * 2400) as i64,
            );
            let (leaf, panel) = (format!("{rack}/leaf"), format!("{rack}/panel"));
            e.panel(
                &panel,
                &rack,
                "configured.onboarding.panels.panel16.v1",
                top,
            );
            e.switch(&leaf, "leaf", RADIX as u32, leaf_u);
            e.place(&leaf, &rack, top - leaf_u, leaf_u);
            for c in 0..COMPUTERS_PER_ROW {
                let rack_i = c / NODES_PER_RACK;
                // Face of the rack panel: NIC-major, then the label's text order in the rack.
                let ia = p * NODES_PER_RACK
                    + lexical_rank(c, rack_i * NODES_PER_RACK, 1, NODES_PER_RACK);
                // Face of the leaf panel: the leaf port's label in text order over all 16.
                let ib = lexical_rank(c, 0, 1, COMPUTERS_PER_ROW);
                e.routed(
                    (
                        &format!("{}/nic{p}", node(r, c)),
                        &format!("{}/panel", compute_rack(r, rack_i)),
                        ia,
                    ),
                    (&format!("{leaf}/p{c}"), &panel, ib),
                    8,
                    PATCH_MM,
                    TRUNK_MM,
                    PATCH_MM,
                );
            }
            for k in 0..UPLINKS {
                e.direct(
                    &format!("{leaf}/p{}", UPLINK_BASE + k),
                    &format!("{}/spine/p{}", spine_rack(p), r * UPLINKS + k),
                    8,
                    UPLINK_MM,
                );
            }
        }
    }
    for p in 0..PLANES {
        let rack = spine_rack(p);
        let row = rack.strip_suffix("/rack").unwrap().to_owned();
        e.rack(&rack, &row, 0, ((rows + p) * 2400) as i64);
        e.switch(&format!("{rack}/spine"), "spine", RADIX as u32, spine_u);
        e.place(&format!("{rack}/spine"), &rack, top + 1 - spine_u, spine_u);
        e.planes.insert(
            format!("domain:plane{p}"),
            (0..rows)
                .flat_map(|r| (0..COMPUTERS_PER_ROW).map(move |c| (r, c)))
                .map(|(r, c)| format!("{}/nic{p}", node(r, c)))
                .collect(),
        );
    }
    (e, nv)
}

/// Two NICs of one plane are 2 hops apart through their leaf when the computers share a row and
/// 4 hops apart through the plane's spine otherwise.
fn hops(a: &str, b: &str) -> usize {
    let row = |nic: &str| {
        nic.split("rows[")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap()
            .to_owned()
    };
    if row(a) == row(b) {
        2
    } else {
        4
    }
}

fn copied(rows: usize) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = root().join("examples/designs/onboarding-rack-elevation");
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(dir.join(file), tmp.path().join(file)).unwrap();
    }
    for file in [
        "onboarding.v",
        "onboarding_panels.v",
        "onboarding_elevation.v",
    ] {
        fs::copy(
            root().join("libraries/devices").join(file),
            tmp.path().join("lib").join(file),
        )
        .unwrap();
    }
    for file in FILES {
        fs::copy(
            root().join("specifications/configured").join(file),
            tmp.path().join(file),
        )
        .unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(dir.join("design.json")).unwrap()).unwrap();
    manifest["parameters"]["ROWS"] = rows.into();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(FILES);
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}

fn compile(rows: usize) -> oa::BuiltHall {
    let tmp;
    let path = if rows == 2 {
        root().join("examples/designs/onboarding-rack-elevation/design.v")
    } else {
        tmp = copied(rows);
        tmp.path().join("design.v")
    };
    oa::compile_path(&path)
        .unwrap_or_else(|e| panic!("native rack-elevation hall with {rows} rows: {e:#}"))
}

fn all_violations(f: &fabric_model::FabricDef, e: &Expected, nv: &[NvRack]) -> Vec<String> {
    let mut bad = oa::violations(f, e);
    bad.extend(oa::nvlink_violations(f, nv, GPUS as u32));
    bad.extend(oa::plane_violations(f, e, Some(&hops)));
    bad
}

fn verify(rows: usize) {
    let native = compile(rows);
    let f = &native.fabric;
    let (e, nv) = expected(rows);
    oa::check(&native, &e);
    let bad = all_violations(f, &e, &nv);
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(5)]);
    // Counts, as formulas of the parameters.
    let computers = rows * COMPUTERS_PER_ROW;
    let compute_racks = rows * RACKS_PER_ROW;
    let leaves = rows * PLANES;
    let panels = compute_racks + leaves;
    let links = computers * PLANES + leaves * UPLINKS;
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len(),
            f.connections.len(),
            oa::fabric_cable_count(f),
            f.connectors.len(),
            f.transceivers.len()
        ),
        (
            computers,
            leaves + compute_racks + PLANES,
            compute_racks + leaves + PLANES,
            panels,
            links,
            3 * computers * PLANES + leaves * UPLINKS,
            2 * (3 * computers * PLANES + leaves * UPLINKS),
            computers * PLANES + (leaves + PLANES) * RADIX
        )
    );
    let topology = f.internal_topology.as_ref().unwrap();
    assert_eq!(topology.instances.len(), computers);
    assert_eq!(topology.device_forwarding.len(), compute_racks);
    assert_eq!(topology.logical_links.len(), computers * GPUS);
}

#[test]
fn rack_elevation_hall_matches_its_parameter_formulas() {
    verify(2);
}

#[test]
fn rack_elevation_one_row_matches_its_parameter_formulas() {
    verify(1);
}

/// Deliberately wrong halls are reported by the same checks.
#[test]
fn wrong_rack_elevation_halls_are_rejected() {
    let native = compile(2);
    let (e, nv) = expected(2);
    let check = |m: &fabric_model::FabricDef| {
        let mut bad = all_violations(m, &e, &nv);
        bad.extend(oa::route_violations(m));
        bad
    };
    oa::assert_rejects(
        &native.fabric,
        &check,
        vec![
            oa::standard_mutations(),
            oa::common_mutations(),
            oa::panel_mutations(),
            vec![
                (
                    "a GPU wired to the wrong NVLink switch port",
                    Box::new(|m: &mut fabric_model::FabricDef| {
                        let links = &mut m.internal_topology.as_mut().unwrap().logical_links;
                        let mut links = links.iter_mut();
                        let (a, b) = (links.next().unwrap(), links.next().unwrap());
                        std::mem::swap(&mut a.to_port, &mut b.to_port);
                    }),
                ),
                (
                    "a computer with a GPU fewer",
                    Box::new(|m: &mut fabric_model::FabricDef| {
                        let t = m.internal_topology.as_mut().unwrap();
                        t.instances[0].topology.components.pop();
                    }),
                ),
                (
                    "a panel faces order that is not the text order",
                    Box::new(|m: &mut fabric_model::FabricDef| {
                        let faces: Vec<usize> = m
                            .connectors
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| {
                                c.bind_port
                                    .as_deref()
                                    .is_some_and(|p| p.contains("/planes[0]/plane/rack/panel/f"))
                            })
                            .map(|(i, _)| i)
                            .take(2)
                            .collect();
                        let a = m.connectors[faces[0]].bind_port.clone();
                        m.connectors[faces[0]].bind_port = m.connectors[faces[1]].bind_port.clone();
                        m.connectors[faces[1]].bind_port = a;
                    }),
                ),
            ],
        ],
    );
    // A hall built with one row is not the two-row hall, and the reverse.
    let one = compile(1);
    assert!(!all_violations(&one.fabric, &e, &nv).is_empty());
    let (wrong, wrong_nv) = expected(1);
    assert!(!all_violations(&native.fabric, &wrong, &wrong_nv).is_empty());
}

#[test]
fn rack_elevation_rejects_population_beyond_declared_hall() {
    let directory = copied(3);
    let error = oa::compile_path(&directory.path().join("design.v"))
        .err()
        .unwrap();
    assert!(
        format!("{error:#}").contains("rt_error_onboarding_rows_must_be_one_or_two"),
        "{error:#}"
    );
}
