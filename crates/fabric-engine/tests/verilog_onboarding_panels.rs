#![cfg(feature = "verilog")]
//! The structured-cabling onboarding hall (`examples/designs/onboarding-structured-cabling`) is
//! verified by analysis, not by comparison with a saved expansion (RT-ARCH-809).
//!
//! The hall is written below as formulas of its parameters: computer `c` of a row (rack `c / 4`,
//! node `c % 4`) patches NIC `p` 1 m to front face `p * 4 + c % 4` of its rack panel, the
//! straight-through back face runs a 14 m trunk to back face `c` of the row's plane-`p` leaf
//! panel, and face `c` patches 1 m to leaf port `c`; leaf uplink `k` runs 18 m to port
//! `row * 8 + k` of the plane-`p` spine. The built model is checked against those formulas, the
//! specification's panel declarations, the product's physical route tracer, port-level plane
//! isolation, `validate_materialized` and the persistence round trip, and the same checks are
//! shown to reject deliberately wrong halls.
#[path = "support/onboarding_analysis.rs"]
mod oa;
use oa::Expected;
use serde_json::Value;
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const PLANES: usize = 4;
const RACKS_PER_ROW: usize = 2;
const NODES_PER_RACK: usize = 4;
const COMPUTERS_PER_ROW: usize = RACKS_PER_ROW * NODES_PER_RACK;
const RADIX: usize = 32;
const UPLINK_BASE: usize = 16;
const UPLINKS: usize = 8;
const PATCH_MM: u64 = 1000;
const TRUNK_MM: u64 = 14000;
const UPLINK_MM: u64 = 18000;
const FILES: [&str; 2] = ["onboarding.json", "onboarding-panels.json"];

fn node(r: usize, c: usize) -> String {
    let (k, n) = (c / NODES_PER_RACK, c % NODES_PER_RACK);
    format!("DC/HALL/rows[{r}]/row/racks[{k}]/rack/nodes[{n}]/node")
}
fn compute_rack(r: usize, k: usize) -> String {
    format!("DC/HALL/rows[{r}]/row/racks[{k}]/rack")
}
fn leaf_rack(r: usize, p: usize) -> String {
    format!("DC/HALL/rows[{r}]/row/planes[{p}]/plane/rack")
}
fn spine_rack(p: usize) -> String {
    format!("DC/HALL/planes[{p}]/plane/row/rack")
}

fn expected(rows: usize) -> Expected {
    let mut e = Expected::for_device(&FILES, "configured.onboarding.four.leaf.v1");
    let unit =
        |kind: &str| oa::spec_rack_units(&FILES, &format!("configured.onboarding.four.{kind}.v1"));
    let (node_u, leaf_u, spine_u) = (unit("computer"), unit("leaf"), unit("spine"));
    let top = 42;
    for r in 0..rows {
        let row = format!("DC/HALL/rows[{r}]/row");
        for k in 0..RACKS_PER_ROW {
            let rack = compute_rack(r, k);
            e.rack(&rack, &row, (k * 600) as i64, (r * 2400) as i64);
            e.panel(
                &format!("{rack}/panel"),
                &rack,
                "configured.onboarding.panels.panel16.v1",
                top,
            );
            for n in 0..NODES_PER_RACK {
                let path = format!("{rack}/nodes[{n}]/node");
                e.compute(&path, PLANES as u32, 0, node_u);
                // Nodes stack downward below the panel in the top unit.
                e.place(&path, &rack, top - node_u * (n as u32 + 1), node_u);
            }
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
            e.panel(&panel, &rack, "configured.onboarding.panels.panel8.v1", top);
            e.switch(&leaf, "leaf", RADIX as u32, leaf_u);
            e.place(&leaf, &rack, top - leaf_u, leaf_u);
            for c in 0..COMPUTERS_PER_ROW {
                // Face of the computer's rack panel: NIC-major, node-minor.
                let ia = p * NODES_PER_RACK + c % NODES_PER_RACK;
                e.routed(
                    (
                        &format!("{}/nic{p}", node(r, c)),
                        &format!("{}/panel", compute_rack(r, c / NODES_PER_RACK)),
                        ia,
                    ),
                    (&format!("{leaf}/p{c}"), &panel, c),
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
    e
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
    let dir = root().join("examples/designs/onboarding-structured-cabling");
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(dir.join(file), tmp.path().join(file)).unwrap();
    }
    for file in ["onboarding.v", "onboarding_panels.v"] {
        fs::copy(
            root().join("libraries/devices").join(file),
            tmp.path().join("lib").join(file),
        )
        .unwrap();
    }
    for file in ["onboarding.json", "onboarding-panels.json"] {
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
    manifest["specifications"] = serde_json::json!(["onboarding.json", "onboarding-panels.json"]);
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
        root().join("examples/designs/onboarding-structured-cabling/design.v")
    } else {
        tmp = copied(rows);
        tmp.path().join("design.v")
    };
    oa::compile_path(&path)
        .unwrap_or_else(|e| panic!("native structured-cabling hall with {rows} rows: {e:#}"))
}

fn verify(rows: usize) {
    let native = compile(rows);
    let f = &native.fabric;
    let e = expected(rows);
    oa::check(&native, &e);
    let bad = oa::plane_violations(f, &e, Some(&hops));
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(5)]);
    // Counts, as formulas of the parameters.
    let computers = rows * COMPUTERS_PER_ROW;
    let leaves = rows * PLANES;
    let switches = leaves + PLANES;
    let panel_racks = rows * (RACKS_PER_ROW + PLANES);
    let links = computers * PLANES + leaves * UPLINKS;
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len(),
            f.connections.len(),
            f.transceivers.len()
        ),
        (
            computers,
            switches,
            panel_racks + PLANES,
            panel_racks,
            links,
            computers * PLANES + switches * RADIX
        )
    );
    // A through-panel link is three cables (patch, trunk, patch), an uplink is one.
    assert_eq!(
        oa::fabric_cable_count(f),
        3 * computers * PLANES + leaves * UPLINKS
    );
    assert_eq!(f.connectors.len(), 2 * oa::fabric_cable_count(f));
    assert!(f
        .internal_topology
        .as_ref()
        .is_none_or(|i| i.instances.is_empty()));
}

#[test]
fn structured_cabling_hall_matches_its_parameter_formulas() {
    verify(2);
}

#[test]
fn structured_cabling_one_row_matches_its_parameter_formulas() {
    verify(1);
}

/// Deliberately wrong halls are reported by the same checks.
#[test]
fn wrong_structured_cabling_halls_are_rejected() {
    let native = compile(2);
    let e = expected(2);
    let check = |m: &fabric_model::FabricDef| {
        let mut bad = oa::violations(m, &e);
        bad.extend(oa::plane_violations(m, &e, Some(&hops)));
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
            vec![(
                "a trunk landing on the neighbour's panel face",
                Box::new(|m: &mut fabric_model::FabricDef| {
                    let c = m
                        .connectors
                        .iter_mut()
                        .find(|c| {
                            c.bind_port
                                .as_deref()
                                .is_some_and(|p| p.ends_with("/panel/b0"))
                        })
                        .unwrap();
                    c.bind_port = c
                        .bind_port
                        .as_ref()
                        .map(|p| p.replace("/panel/b0", "/panel/b1"));
                }),
            )],
        ],
    );
    // A hall built with one row is not the two-row hall, and the reverse.
    let one = compile(1);
    assert!(!oa::violations(&one.fabric, &e).is_empty());
    assert!(!oa::violations(&native.fabric, &expected(1)).is_empty());
}

#[test]
fn structured_cabling_rejects_population_beyond_declared_hall() {
    let directory = copied(3);
    let error = oa::compile_path(&directory.path().join("design.v"))
        .err()
        .unwrap();
    assert!(
        format!("{error:#}").contains("rt_error_onboarding_rows_must_be_one_or_two"),
        "{error:#}"
    );
}
