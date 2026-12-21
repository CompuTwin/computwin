#![cfg(feature = "verilog")]
//! The 128-GPU AI cluster (`examples/designs/onboarding-ai-cluster-128`) is verified by analysis,
//! not by comparison with a saved expansion (RT-ARCH-809).
//!
//! The hall is written below as formulas of its parameters (ROWS rows of 8 compute racks of 8
//! eight-GPU computers, 4 planes, 4 leaf racks per row and plane, `S = 2 * ROWS` spines per
//! plane). Computer `c` of a row (rack `c / 8`) patches NIC `p` 2 m to face `p * 8 + rank` of its
//! rack panel, where `rank` orders the rack's peer labels `c` as text; the back face runs a 15 m
//! trunk to the panel of leaf rack `c % 4` of plane `p`, whose 16 faces order the labels
//! `c % 4, c % 4 + 4, ...` as text, and a 2 m patch reaches that leaf's port `c / 4`. Leaf
//! `q = row * 4 + l` sends uplink `k` 27 m to spine `(q + k) % S`, port `q * (16 / S) + k / S`, so
//! every spine port is cabled exactly once. Inside each rack the NVLink switch has one port per
//! GPU. The built model is checked against those formulas, the specification's panel
//! declarations, the product's physical route tracer, port-level plane isolation,
//! `validate_materialized` and the persistence round trip, and the same checks are shown to
//! reject deliberately wrong halls.
#[path = "support/onboarding_analysis.rs"]
mod oa;
use oa::{lexical_rank, Expected, NvRack};
use serde_json::Value;
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const PLANES: usize = 4;
const RACKS_PER_ROW: usize = 8;
const NODES_PER_RACK: usize = 8;
const COMPUTERS_PER_ROW: usize = RACKS_PER_ROW * NODES_PER_RACK;
const LEAVES_PER_ROW_PLANE: usize = 4;
const GPUS: usize = 8;
const LEAF_RADIX: usize = 32;
const LEAF_DOWN: usize = 16;
const SPINE_RADIX: usize = 32;
const NVLINK_PORTS: usize = NODES_PER_RACK * GPUS;
const PATCH_MM: u64 = 2000;
const TRUNK_MM: u64 = 15000;
const UPLINK_MM: u64 = 27000;
const FILES: [&str; 2] = ["onboarding.json", "onboarding-cluster.json"];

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
fn leaf_rack(r: usize, p: usize, l: usize) -> String {
    format!("DC/HALL/rows[{r}]/row/planes[{p}]/plane/racks[{l}]/rack")
}
fn spine_rack(p: usize, s: usize) -> String {
    format!("DC/HALL/planes[{p}]/plane/spine_row/racks[{s}]/rack")
}

fn expected(rows: usize) -> (Expected, Vec<NvRack>) {
    let mut e = Expected::for_device(&FILES, "configured.onboarding.cluster.leaf.v1");
    let unit = |kind: &str| {
        oa::spec_rack_units(&FILES, &format!("configured.onboarding.cluster.{kind}.v1"))
    };
    let (node_u, switching_u, leaf_u, spine_u) = (
        unit("computer"),
        unit("nvswitch"),
        unit("leaf"),
        unit("spine"),
    );
    let top = 42;
    let spines = 2 * rows;
    let mut nv = Vec::new();
    for r in 0..rows {
        let row = format!("DC/HALL/rows[{r}]/row");
        for k in 0..RACKS_PER_ROW {
            let rack = compute_rack(r, k);
            e.rack(&rack, &row, (k * 600) as i64, (r * 2400) as i64);
            // The panel sits in the bottom units, the NVLink switch above it, the computers on top.
            e.panel(
                &format!("{rack}/panel"),
                &rack,
                "configured.onboarding.cluster.panel32.v1",
                1,
            );
            let switching = format!("{rack}/switching");
            e.switch(&switching, "nvlink", NVLINK_PORTS as u32, switching_u);
            e.place(&switching, &rack, 34, switching_u);
            let mut nodes = Vec::new();
            for n in 0..NODES_PER_RACK {
                let path = format!("{rack}/nodes[{n}]/node");
                e.compute(&path, PLANES as u32, GPUS as u32, node_u);
                e.place(&path, &rack, top + 1 - node_u * (n as u32 + 1), node_u);
                nodes.push(path);
            }
            nv.push(NvRack {
                rack,
                nodes,
                switch: switching,
            });
        }
        for p in 0..PLANES {
            for l in 0..LEAVES_PER_ROW_PLANE {
                let rack = leaf_rack(r, p, l);
                let x = ((RACKS_PER_ROW + p * LEAVES_PER_ROW_PLANE + l) * 600) as i64;
                e.rack(&rack, &row, x, (r * 2400) as i64);
                let (leaf, panel) = (format!("{rack}/leaf"), format!("{rack}/panel"));
                e.panel(
                    &panel,
                    &rack,
                    "configured.onboarding.cluster.panel16.v1",
                    top,
                );
                e.switch(&leaf, "leaf", LEAF_RADIX as u32, leaf_u);
                e.place(&leaf, &rack, top - leaf_u, leaf_u);
                // Computers `c ≡ l (mod 4)` of the row land on this leaf, port `c / 4`.
                for c in (l..COMPUTERS_PER_ROW).step_by(LEAVES_PER_ROW_PLANE) {
                    let rack_i = c / NODES_PER_RACK;
                    let ia = p * NODES_PER_RACK
                        + lexical_rank(c, rack_i * NODES_PER_RACK, 1, NODES_PER_RACK);
                    let ib = lexical_rank(c, l, LEAVES_PER_ROW_PLANE, LEAF_DOWN);
                    e.routed(
                        (
                            &format!("{}/nic{p}", node(r, c)),
                            &format!("{}/panel", compute_rack(r, rack_i)),
                            ia,
                        ),
                        (&format!("{leaf}/p{}", c / LEAVES_PER_ROW_PLANE), &panel, ib),
                        8,
                        PATCH_MM,
                        TRUNK_MM,
                        PATCH_MM,
                    );
                }
                // Uplink `k` of leaf `q` goes round-robin over the plane's spines.
                let q = r * LEAVES_PER_ROW_PLANE + l;
                for k in 0..LEAF_RADIX - LEAF_DOWN {
                    let s = (q + k) % spines;
                    let port = q * (LEAF_RADIX - LEAF_DOWN) / spines + k / spines;
                    e.direct(
                        &format!("{leaf}/p{}", LEAF_DOWN + k),
                        &format!("{}/spine/p{port}", spine_rack(p, s)),
                        8,
                        UPLINK_MM,
                    );
                }
            }
        }
    }
    for p in 0..PLANES {
        let row = format!("DC/HALL/planes[{p}]/plane/spine_row");
        for s in 0..spines {
            let rack = spine_rack(p, s);
            e.rack(&rack, &row, (s * 600) as i64, ((rows + p) * 2400) as i64);
            e.switch(
                &format!("{rack}/spine"),
                "spine",
                SPINE_RADIX as u32,
                spine_u,
            );
            e.place(&format!("{rack}/spine"), &rack, top + 1 - spine_u, spine_u);
        }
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

/// Two NICs of one plane are 2 hops apart when their computers share a leaf (same row and same
/// `c % 4`) and 4 hops apart through a spine otherwise: every leaf has 16 uplinks, at least one
/// to each of the `2 * ROWS` spines.
fn hops(a: &str, b: &str) -> usize {
    let leaf = |nic: &str| {
        let num = |key: &str| -> usize {
            nic.split(key)
                .nth(1)
                .unwrap()
                .split(']')
                .next()
                .unwrap()
                .parse()
                .unwrap()
        };
        (
            num("rows["),
            (num("racks[") * NODES_PER_RACK + num("nodes[")) % LEAVES_PER_ROW_PLANE,
        )
    };
    if leaf(a) == leaf(b) {
        2
    } else {
        4
    }
}

fn copied(rows: usize) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = root().join("examples/designs/onboarding-ai-cluster-128");
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(dir.join(file), tmp.path().join(file)).unwrap();
    }
    for file in ["onboarding.v", "onboarding_cluster.v"] {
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
        root().join("examples/designs/onboarding-ai-cluster-128/design.v")
    } else {
        tmp = copied(rows);
        tmp.path().join("design.v")
    };
    oa::compile_path(&path).unwrap_or_else(|e| panic!("native AI cluster with {rows} rows: {e:#}"))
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
    let spines = 2 * rows;
    let computers = rows * COMPUTERS_PER_ROW;
    let compute_racks = rows * RACKS_PER_ROW;
    let leaves = rows * PLANES * LEAVES_PER_ROW_PLANE;
    let spine_switches = PLANES * spines;
    let uplinks = leaves * (LEAF_RADIX - LEAF_DOWN);
    let links = computers * PLANES + uplinks;
    let cables = 3 * computers * PLANES + uplinks;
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
            compute_racks + leaves + spine_switches,
            compute_racks + leaves + spine_switches,
            compute_racks + leaves,
            links,
            cables,
            2 * cables,
            computers * PLANES + (leaves + spine_switches) * LEAF_RADIX
        )
    );
    // Every spine port is cabled exactly once: the leaves' uplinks exactly fill the spines.
    let graph = oa::generic::DeviceGraph::new(f);
    for (spine, tier) in &graph.switches {
        if tier == "spine" {
            assert_eq!(graph.degree(spine), SPINE_RADIX, "{spine}");
        }
    }
    // The AI cluster claims no vendor power figure.
    assert!(native.checks.producer.power_budgets.is_empty());
    for component in native.components.values() {
        assert!(!component.facts.contains_key("power"));
    }
}

#[test]
fn ai_cluster_matches_its_parameter_formulas() {
    verify(2);
}

#[test]
fn ai_cluster_smaller_population_matches_its_parameter_formulas() {
    verify(1);
}

/// Deliberately wrong clusters are reported by the same checks.
#[test]
fn wrong_ai_clusters_are_rejected() {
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
                    "a leaf uplink moved to the next spine port",
                    Box::new(|m: &mut fabric_model::FabricDef| {
                        let c = m
                            .connections
                            .iter_mut()
                            .find(|c| c.dst_path.contains("/spine/p0"))
                            .unwrap();
                        c.dst_path = c.dst_path.replace("/spine/p0", "/spine/p31");
                    }),
                ),
            ],
        ],
    );
    // A cluster built with one row is not the two-row cluster, and the reverse.
    let one = compile(1);
    assert!(!all_violations(&one.fabric, &e, &nv).is_empty());
    let (wrong, wrong_nv) = expected(1);
    assert!(!all_violations(&native.fabric, &wrong, &wrong_nv).is_empty());
}

#[test]
fn ai_cluster_rejects_outside_explicit_supported_row_domain() {
    let directory = copied(3);
    let error = oa::compile_path(&directory.path().join("design.v"))
        .err()
        .unwrap();
    assert!(
        format!("{error:#}").contains("rt_error_onboarding_cluster_supported_rows_are_one_or_two"),
        "{error:#}"
    );
}
