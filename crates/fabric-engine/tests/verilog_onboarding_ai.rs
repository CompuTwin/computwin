#![cfg(feature = "verilog")]
//! The AI-training onboarding hall (`examples/designs/onboarding-ai-training`) is verified by
//! analysis, not by comparison with a saved expansion (RT-ARCH-809).
//!
//! The hall is written below as formulas of its one parameter, the GPU budget `B`. A compute rack
//! holds 8 computers of 8 GPUs (64 GPUs), so `R = B / 64` racks are built (at most the 8 slots
//! of the facility, and at least 2 so that both halls have a rack). Rows are `W` racks wide with
//! `W = R / 2` when `R` is even and `R / 2 <= 2`, else 2; hall `h` gets `R / 2 + (h < R % 2)`
//! racks in `ceil(racks / W)` rows, and the last row may be partly populated. Computer `c` of a
//! row patches NIC `p` 2 m to face `p * 8 + rank` of its rack panel, where `rank` orders the
//! rack's peer labels `c` as text; the back face runs an 18 m trunk to the row's plane-`p` leaf
//! panel, whose faces order the labels `0..C` (`C` computers in the row) as text, and a 2 m patch
//! reaches leaf port `c`. Row `i = h * rows(0) + r` is leaf ordinal `i`; its uplink `k` runs 75 m
//! to spine `(i + k) % 4` (hall `s / 2`, rack `s % 2`), port `i * W * 2 + k / 4`; spine `s` of a
//! plane reaches core hall `(s + k) % 2`, port `s * 16 + k / 2`, with uplink `k` of 32. Inside
//! each rack the NVLink switch has one port per GPU. The built model is checked against those
//! formulas, the specification's panel declarations, the product's physical route tracer,
//! port-level plane isolation, `validate_materialized` and the persistence round trip, and the
//! same checks are shown to reject deliberately wrong halls. A budget the formulas cannot
//! realize is rejected by the design.
#[path = "support/onboarding_analysis.rs"]
mod oa;
use oa::{lexical_rank, Expected, NvRack};
use serde_json::Value;
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const HALLS: usize = 2;
const PLANES: usize = 4;
const NODES_PER_RACK: usize = 8;
const GPUS: usize = 8;
const GPUS_PER_RACK: usize = NODES_PER_RACK * GPUS;
const RADIX: usize = 64;
const LEAF_DOWN: usize = 32;
const SPINES_PER_PLANE: usize = 4;
const SPINE_RACKS_PER_HALL: usize = 2;
const FACILITY_RACK_SLOTS: usize = 8;
const PATCH_MM: u64 = 2000;
const TRUNK_MM: u64 = 18000;
const LONG_MM: u64 = 75000;
const HALL_PITCH_MM: usize = 70000;
const RACK_PITCH_MM: usize = 650;
const ROW_PITCH_MM: usize = 2400;
const FILES: [&str; 3] = [
    "onboarding.json",
    "onboarding-panels.json",
    "onboarding-ai.json",
];

/// The population the formulas derive from the GPU budget.
struct Plan {
    racks: usize,
    width: usize,
}

impl Plan {
    fn new(budget: usize) -> Self {
        let racks = budget / GPUS_PER_RACK;
        let width = if racks % 2 == 0 && racks / 2 <= 2 {
            racks / 2
        } else {
            2
        };
        Self { racks, width }
    }
    fn hall_racks(&self, h: usize) -> usize {
        self.racks / 2 + usize::from(h < self.racks % 2)
    }
    fn rows(&self, h: usize) -> usize {
        self.hall_racks(h).div_ceil(self.width)
    }
    /// Compute racks in row `r` of hall `h`: full rows are `width` wide, the last may be shorter.
    fn row_racks(&self, h: usize, r: usize) -> usize {
        self.width.min(self.hall_racks(h) - r * self.width)
    }
    fn leaf_ordinal(&self, h: usize, r: usize) -> usize {
        h * self.rows(0) + r
    }
    fn leaf_rows(&self) -> usize {
        (0..HALLS).map(|h| self.rows(h)).sum()
    }
}

fn rack_path(h: usize, r: usize, k: usize) -> String {
    format!("DC/halls[{h}]/hall/rows[{r}]/row/racks[{k}]/rack")
}
fn node(h: usize, r: usize, c: usize) -> String {
    format!(
        "{}/nodes[{}]/node",
        rack_path(h, r, c / NODES_PER_RACK),
        c % NODES_PER_RACK
    )
}
fn leaf_rack(h: usize, r: usize, p: usize) -> String {
    format!("DC/halls[{h}]/hall/rows[{r}]/row/planes[{p}]/plane/rack")
}
fn spine_rack(h: usize, p: usize, s: usize) -> String {
    format!("DC/halls[{h}]/hall/planes[{p}]/plane/spine_row/racks[{s}]/rack")
}
fn core_rack(h: usize, p: usize) -> String {
    format!("DC/halls[{h}]/hall/planes[{p}]/plane/core_row/racks[0]/rack")
}

fn expected(budget: usize) -> (Expected, Vec<NvRack>) {
    let plan = Plan::new(budget);
    assert!(
        (HALLS..=FACILITY_RACK_SLOTS).contains(&plan.racks),
        "budget {budget} is not buildable"
    );
    let mut e = Expected::for_device(&FILES, "configured.onboarding.ai.leaf.v1");
    let unit =
        |kind: &str| oa::spec_rack_units(&FILES, &format!("configured.onboarding.ai.{kind}.v1"));
    let (node_u, switching_u, leaf_u, spine_u, core_u) = (
        unit("computer"),
        unit("nvswitch"),
        unit("leaf"),
        unit("spine"),
        unit("core"),
    );
    let top = 42;
    let leaf_panel = format!("configured.onboarding.ai.panel{}.v1", plan.width * 8);
    let mut nv = Vec::new();
    let max_rows = plan.rows(0);
    for h in 0..HALLS {
        let hall_x = h * HALL_PITCH_MM;
        for r in 0..plan.rows(h) {
            let row = format!("DC/halls[{h}]/hall/rows[{r}]/row");
            let active = plan.row_racks(h, r) * NODES_PER_RACK;
            for k in 0..plan.row_racks(h, r) {
                let rack = rack_path(h, r, k);
                e.rack(
                    &rack,
                    &row,
                    (hall_x + k * RACK_PITCH_MM) as i64,
                    (r * ROW_PITCH_MM) as i64,
                );
                e.panel(
                    &format!("{rack}/panel"),
                    &rack,
                    "configured.onboarding.ai.panel32.v1",
                    32,
                );
                let switching = format!("{rack}/switching");
                e.switch(&switching, "nvlink", GPUS_PER_RACK as u32, switching_u);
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
            let ordinal = plan.leaf_ordinal(h, r);
            for p in 0..PLANES {
                let rack = leaf_rack(h, r, p);
                let x = hall_x + (plan.width + p) * RACK_PITCH_MM;
                e.rack(&rack, &row, x as i64, (r * ROW_PITCH_MM) as i64);
                let (leaf, panel) = (format!("{rack}/leaf"), format!("{rack}/panel"));
                e.panel(&panel, &rack, &leaf_panel, top);
                e.switch(&leaf, "leaf", RADIX as u32, leaf_u);
                e.place(&leaf, &rack, top - leaf_u, leaf_u);
                for c in 0..active {
                    let rack_i = c / NODES_PER_RACK;
                    let ia = p * NODES_PER_RACK
                        + lexical_rank(c, rack_i * NODES_PER_RACK, 1, NODES_PER_RACK);
                    let ib = lexical_rank(c, 0, 1, active);
                    e.routed(
                        (
                            &format!("{}/nic{p}", node(h, r, c)),
                            &format!("{}/panel", rack_path(h, r, rack_i)),
                            ia,
                        ),
                        (&format!("{leaf}/p{c}"), &panel, ib),
                        8,
                        PATCH_MM,
                        TRUNK_MM,
                        PATCH_MM,
                    );
                }
                for k in 0..plan.width * NODES_PER_RACK {
                    let s = (ordinal + k) % SPINES_PER_PLANE;
                    let port = ordinal * plan.width * 2 + k / 4;
                    e.direct(
                        &format!("{leaf}/p{}", LEAF_DOWN + k),
                        &format!(
                            "{}/spine/p{port}",
                            spine_rack(s / SPINE_RACKS_PER_HALL, p, s % SPINE_RACKS_PER_HALL)
                        ),
                        8,
                        LONG_MM,
                    );
                }
            }
        }
        for p in 0..PLANES {
            let spine_row = format!("DC/halls[{h}]/hall/planes[{p}]/plane/spine_row");
            let z = ((max_rows + p) * ROW_PITCH_MM) as i64;
            for s in 0..SPINE_RACKS_PER_HALL {
                let rack = spine_rack(h, p, s);
                e.rack(&rack, &spine_row, (hall_x + s * RACK_PITCH_MM) as i64, z);
                e.switch(&format!("{rack}/spine"), "spine", RADIX as u32, spine_u);
                e.place(&format!("{rack}/spine"), &rack, top + 1 - spine_u, spine_u);
            }
            let rack = core_rack(h, p);
            let row = format!("DC/halls[{h}]/hall/planes[{p}]/plane/core_row");
            e.rack(
                &rack,
                &row,
                hall_x as i64,
                ((max_rows + p + 4) * ROW_PITCH_MM) as i64,
            );
            e.switch(&format!("{rack}/core"), "core", RADIX as u32, core_u);
            e.place(&format!("{rack}/core"), &rack, top + 1 - core_u, core_u);
        }
    }
    // Spine `s` of plane `p` (hall `s / 2`, rack `s % 2`): uplink `k` of 32 to a core.
    for p in 0..PLANES {
        for s in 0..SPINES_PER_PLANE {
            for k in 0..RADIX - LEAF_DOWN {
                e.direct(
                    &format!(
                        "{}/spine/p{}",
                        spine_rack(s / SPINE_RACKS_PER_HALL, p, s % SPINE_RACKS_PER_HALL),
                        LEAF_DOWN + k
                    ),
                    &format!("{}/core/p{}", core_rack((s + k) % HALLS, p), s * 16 + k / 2),
                    8,
                    LONG_MM,
                );
            }
        }
    }
    for p in 0..PLANES {
        let mut members = std::collections::BTreeSet::new();
        for h in 0..HALLS {
            for r in 0..plan.rows(h) {
                for c in 0..plan.row_racks(h, r) * NODES_PER_RACK {
                    members.insert(format!("{}/nic{p}", node(h, r, c)));
                }
            }
        }
        e.planes.insert(format!("domain:plane{p}"), members);
    }
    (e, nv)
}

fn copied(budget: usize) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = root().join("examples/designs/onboarding-ai-training");
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(dir.join(file), tmp.path().join(file)).unwrap();
    }
    for file in ["onboarding.v", "onboarding_panels.v", "onboarding_ai.v"] {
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
    manifest["parameters"]["GPU_BUDGET"] = budget.into();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(FILES);
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}

fn compile(budget: usize) -> oa::BuiltHall {
    let tmp;
    let path = if budget == 512 {
        root().join("examples/designs/onboarding-ai-training/design.v")
    } else {
        tmp = copied(budget);
        tmp.path().join("design.v")
    };
    oa::compile_path(&path)
        .unwrap_or_else(|e| panic!("native AI training hall with budget {budget}: {e:#}"))
}

fn all_violations(f: &fabric_model::FabricDef, e: &Expected, nv: &[NvRack]) -> Vec<String> {
    let mut bad = oa::violations(f, e);
    bad.extend(oa::nvlink_violations(f, nv, GPUS as u32));
    bad.extend(oa::plane_violations(f, e, None));
    bad
}

fn verify(budget: usize) {
    let plan = Plan::new(budget);
    let native = compile(budget);
    let f = &native.fabric;
    let (e, nv) = expected(budget);
    oa::check(&native, &e);
    let bad = all_violations(f, &e, &nv);
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(5)]);
    // Counts, as formulas of the parameters.
    let computers = plan.racks * NODES_PER_RACK;
    let leaves = plan.leaf_rows() * PLANES;
    let spines = HALLS * PLANES * SPINE_RACKS_PER_HALL;
    let cores = HALLS * PLANES;
    let switches = leaves + spines + cores + plan.racks;
    let racks = plan.racks + leaves + spines + cores;
    let leaf_uplinks = leaves * plan.width * NODES_PER_RACK;
    let spine_uplinks = PLANES * SPINES_PER_PLANE * (RADIX - LEAF_DOWN);
    let links = computers * PLANES + leaf_uplinks + spine_uplinks;
    let cables = 3 * computers * PLANES + leaf_uplinks + spine_uplinks;
    let optics = (computers * PLANES) + (leaves + spines + cores) * RADIX;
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
            switches,
            racks,
            plan.racks + leaves,
            links,
            cables,
            2 * cables,
            optics
        )
    );
    // Both halls have a leaf in every plane, which is what the design's population guard
    // protects, and the facility has room for the racks.
    assert!(plan.leaf_rows() * PLANES >= HALLS * PLANES);
    assert!(plan.racks <= FACILITY_RACK_SLOTS);
    // Every computer is 8 GPUs: the declared budget is met by whole racks, never exceeded.
    assert!(plan.racks * GPUS_PER_RACK <= budget && budget < (plan.racks + 1) * GPUS_PER_RACK);
    // The authored configured power of each compute rack (an input of the specification).
    assert!(native.checks.producer.power_budgets.is_empty());
    for rack in &nv {
        let bound = &native.components[&rack.rack];
        assert_eq!(bound.facts["power"].value, Some(72_000_000));
        assert_eq!(
            bound.specification.facts.power_basis,
            Some(fabric_verilog::specification::PowerBasis::Configured)
        );
    }
}

#[test]
fn ai_training_matches_its_parameter_formulas() {
    verify(512);
}

#[test]
fn ai_training_smaller_budget_matches_its_parameter_formulas() {
    verify(256);
}

#[test]
fn ai_training_interior_gpu_budget_matches_partial_rows() {
    // 400 GPUs build 6 racks: two rows of 2 and 1 racks per hall; the last row is partial.
    let plan = Plan::new(400);
    assert_eq!(
        (plan.rows(0), plan.row_racks(0, 0), plan.row_racks(0, 1)),
        (2, 2, 1)
    );
    verify(400);
}

#[test]
fn ai_training_minimum_feasible_budget_matches_both_halls() {
    verify(128);
}

#[test]
fn ai_training_upper_interior_budget_retains_eight_complete_racks() {
    assert_eq!(Plan::new(575).racks, FACILITY_RACK_SLOTS);
    verify(575);
}

/// Deliberately wrong halls are reported by the same checks.
#[test]
fn wrong_ai_training_halls_are_rejected() {
    let native = compile(400);
    let (e, nv) = expected(400);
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
                    "a spine uplink moved to the other core hall",
                    Box::new(|m: &mut fabric_model::FabricDef| {
                        let c = m
                            .connections
                            .iter_mut()
                            .find(|c| {
                                c.dst_path
                                    .contains("/halls[0]/hall/planes[0]/plane/core_row")
                            })
                            .unwrap();
                        c.dst_path = c.dst_path.replace("/halls[0]/", "/halls[1]/");
                    }),
                ),
                (
                    "the last computer of the partial row missing",
                    Box::new(|m: &mut fabric_model::FabricDef| {
                        m.computes.pop();
                    }),
                ),
            ],
        ],
    );
    // A different budget builds a different hall.
    let other = compile(256);
    assert!(!all_violations(&other.fabric, &e, &nv).is_empty());
    let (wrong, wrong_nv) = expected(256);
    assert!(!all_violations(&native.fabric, &wrong, &wrong_nv).is_empty());
}

#[test]
fn ai_training_rejects_budget_below_one_complete_rack() {
    let directory = copied(63);
    let error = oa::compile_path(&directory.path().join("design.v"))
        .err()
        .unwrap();
    assert!(
        format!("{error:#}").contains("rt_error_ai_budget_below_one_rack"),
        "{error:#}"
    );
}

#[test]
fn ai_training_rejects_population_below_hall_plane_minimum() {
    // One rack cannot give both halls a leaf in each of the four planes: the formulas would
    // build 1 row of leaves, 4 leaves, where 2 halls x 4 planes need 8.
    for budget in [64, 127] {
        let racks = budget / GPUS_PER_RACK;
        assert_eq!(racks, 1);
        assert!(Plan::new(budget).leaf_rows() * PLANES < HALLS * PLANES);
        let directory = copied(budget);
        let result = oa::compile_path(&directory.path().join("design.v"));
        let error = result.err().unwrap_or_else(|| {
            panic!("native budget {budget} accepted a population below the hall-plane minimum")
        });
        assert!(
            format!("{error:#}")
                .contains("rt_error_ai_population_below_two_hall_four_plane_minimum"),
            "{error:#}"
        );
    }
}

#[test]
fn ai_training_rejects_required_population_beyond_authored_facility() {
    for budget in [600, 1024] {
        assert!(budget / GPUS_PER_RACK > FACILITY_RACK_SLOTS);
        let directory = copied(budget);
        let error = oa::compile_path(&directory.path().join("design.v"))
            .err()
            .unwrap();
        assert!(
            format!("{error:#}").contains("rt_error_ai_required_racks_exceed_eight_slot_facility"),
            "{error:#}"
        );
    }
}
