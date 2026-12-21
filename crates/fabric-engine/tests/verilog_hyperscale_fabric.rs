#![cfg(feature = "verilog")]
//! The 2 GW fixture as the owner's striped-row datacenter (RT-ARCH-814 decisions 35 to 38, step
//! 4b.3i), verified by analysis: the wiring of `tests/fixtures/verilog/hyperscale-2gw` is a closed
//! form of its dimensions and the product's lane links, checks and counts must equal it. No saved
//! expansion is read. The closed form is stated once, in `support/hyperscale_closed_form.rs`.
//!
//! Dimensions: HALLS compute halls on FLOORS floors, SPINE_HALLS spine halls (on the centre
//! floors), ROWS rows per hall (even), RACKS node racks per row (even, 2 to 14) and SPINE_FACES.
//! With `D = 9 RACKS / 2` faces down and up on every leaf, `TR = 2 D` trunks per row pair and plane
//! and `CH(h) = TR div SPINE_HALLS + (h < TR mod SPINE_HALLS)` classes in spine hall `h`:
//!
//! * node (rack `r`, node `n`, face `f`, lane `y`): `q = 18 (r mod 2) + n`, module `q div 4`, in
//!   face `i = q mod 4`, out face `o = (i + y) mod 4`, plane `4 f + o`, leaf rack `f div 2`, group
//!   `f mod 2`, leaf `o`, down face `9 (r div 2) + q div 4`, position `i`;
//! * up face `t` of the leaf of plane `P` of row `row`, lane `z`: out face `o2 = (row mod 2 + z)
//!   mod 2`, trunk `T = 2 t + o2`, spine hall `T mod SPINE_HALLS`, class `T div SPINE_HALLS`; a
//!   plane that fits one spine has one per class and face = row pair, otherwise the round robin
//!   of the cells (see the support module).
#[path = "support/hyperscale_closed_form.rs"]
mod closed_form;
#[path = "support/isolated.rs"]
mod isolated;
use closed_form::*;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> PathBuf {
    root().join("tests/fixtures/verilog/hyperscale-2gw")
}

const fn cfg(
    halls: usize,
    floors: usize,
    spine_halls: usize,
    rows: usize,
    racks: usize,
    floor_scope: usize,
    spine_faces: usize,
) -> Cfg {
    Cfg {
        halls,
        floors,
        spine_halls,
        rows,
        racks,
        floor_scope,
        spine_faces,
    }
}

/// The reduced builds. Every one is a different form of the design.
const CFGS: [Cfg; 10] = [
    // 0: SPINE_HALLS = 1, the single_floor form, two halls, a plane that fits one spine.
    cfg(2, 1, 1, 2, 2, 0, 128),
    // 1: two floors with two spine halls (classes 9 and 9).
    cfg(2, 2, 2, 2, 2, 0, 128),
    // 2: four floors with four spine halls (classes 5, 5, 4, 4: two sizes of spine hall).
    cfg(4, 4, 4, 2, 2, 0, 128),
    // 3: the multi_floor form with one floor (a floor scope).
    cfg(2, 1, 1, 2, 2, 1, 128),
    // 4: two row pairs per hall, 4 racks per row (D = 18), two spine halls.
    cfg(2, 2, 2, 4, 4, 0, 128),
    // 5: 6 racks per row (D = 27, an odd number of 9 faces per panel pair).
    cfg(2, 1, 1, 2, 6, 0, 128),
    // 6: 12 racks per row (D = 54 > 48, so 4 planes per row-end rack and 8 racks per row pair).
    cfg(1, 1, 1, 2, 12, 0, 128),
    // 7: the covering of 4 cells of 2 row pairs (SPINE_FACES 4): 8 row pairs, 3 rounds of 2 spines.
    cfg(8, 1, 1, 2, 2, 0, 4),
    // 8: the covering of 6 cells of 2 row pairs: 12 row pairs, 5 rounds of 3 spines, two floors.
    cfg(12, 2, 2, 2, 2, 0, 4),
    // 9: a plane that fits one spine of 8 faces with room to spare (4 row pairs).
    cfg(4, 2, 2, 2, 2, 0, 8),
];
const SH1: usize = 0;
const SH2: usize = 1;
const COVER4: usize = 7;
const COVER6: usize = 8;

/// The fixture staged with `cfg`; `edit` may rewrite a source by file name.
fn stage(cfg: Cfg, edit: impl Fn(&str, String) -> String) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        let text = fs::read_to_string(fixture().join(name)).unwrap();
        fs::write(dir.path().join(name), edit(name, text)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture().join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({
        "HALLS": cfg.halls, "FLOORS": cfg.floors, "SPINE_HALLS": cfg.spine_halls,
        "ROWS_PER_HALL": cfg.rows, "RACKS_PER_ROW": cfg.racks,
        "FLOOR_SCOPE": cfg.floor_scope, "SPINE_FACES": cfg.spine_faces
    });
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 1800,
        // The default resolution watchdog is 300 s. Measured on the cluster (2026-11-18, tinkara,
        // 8 CPU, release): two full-dimension halls compile in 182.5 s alone, 20.9 s of it the
        // stage that holds the per-plane hop and latency bounds (anchored latency tally: one
        // search per leaf hub, not one per terminal; it was 1,362 s and 1,178 s
        // with one search per terminal on 2026-11-17). The gate runs about 1.6 times slower
        // than a lone job, 292 s; 700 s leaves a factor of 2.4 over that.
        "resolution_seconds": 700,
        "constraint_commands": 5000000,
        "constraint_memory_bytes": 34359738368u64,

    });
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

#[derive(Debug)]
struct HyperscaleCompiled {
    fabric: fabric_model::FabricDef,
    link_configurations: BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable>,
}

fn cable_configs_from_stored(
    stored: &fabric_engine::model_store::StoredModel,
) -> BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable> {
    use fabric_model::normalized::{RowKey, Table};
    let mut out = BTreeMap::new();
    let model = &stored.model;
    for (path, binding_id) in stored.component_tables().unwrap().components {
        let binding = &stored.bindings.bindings[&binding_id];
        let spec = &stored.bindings.specifications[binding["specification_id"].as_str().unwrap()];
        if spec["kind"].as_str() != Some("cable") {
            continue;
        }
        let chain_indices = model.chain_of_path(&path).unwrap();
        let mut cur = model.root;
        for &idx in &chain_indices {
            cur = model.cells_of(cur)[idx as usize].child;
        }
        let base_ty = model.terms[&cur].variant_of.unwrap_or(cur);
        let modes = spec["modes"].as_array().unwrap();
        let mode_val = &modes[0];
        let mode = mode_val["id"].as_str().unwrap().to_owned();
        let rate_bps = mode_val
            .get("rate_bps")
            .and_then(|v| v.get("literal").or(Some(v)))
            .and_then(serde_json::Value::as_u64);
        let length_nm = model
            .rows
            .get(&RowKey {
                term: base_ty,
                table: Table::CableTypes,
                key: String::new(),
            })
            .and_then(|r| r.get("length_nm"))
            .and_then(serde_json::Value::as_u64);
        out.insert(
            path,
            fabric_engine::verilog_constraints::ConfiguredCable {
                mode,
                rate_bps,
                length_nm,
            },
        );
    }
    out
}

fn compile(dir: &Path) -> anyhow::Result<HyperscaleCompiled> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    physical::build_archive(
        &dir.join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(HyperscaleCompiled {
        fabric: stored.fabric()?,
        link_configurations: cable_configs_from_stored(&stored),
    })
}

struct StagedBuild {
    cfg: Cfg,
    dir: tempfile::TempDir,
    compiled: HyperscaleCompiled,
    nodes: Vec<NodeLane>,
    ups: Vec<UpLane>,
}

fn built(index: usize) -> &'static StagedBuild {
    static CELLS: [OnceLock<StagedBuild>; CFGS.len()] = [const { OnceLock::new() }; CFGS.len()];
    CELLS[index].get_or_init(|| {
        let cfg = CFGS[index];
        let dir = stage(cfg, |_, text| text);
        let compiled = compile(dir.path()).unwrap();
        let nodes = node_lanes(&cfg, &compiled.fabric);
        let ups = up_lanes(&cfg, &compiled.fabric);
        StagedBuild {
            cfg,
            dir,
            compiled,
            nodes,
            ups,
        }
    })
}

/// Every reduced build, each built at most once per process. The ten builds are independent (each
/// stages its own directory), so the first caller builds them three at a time, the slowest first,
/// instead of one after the other: the fixture then costs about the slowest build (60 s) rather
/// than their sum (170 s). Three, not ten: a build's working memory is far above what it leaves
/// behind, and the shard that holds these tests runs beside others. Only the tests that read every
/// build call this; a test that needs one build calls `built`, so a shard without the former
/// builds only what it uses.
fn all() -> impl Iterator<Item = &'static StagedBuild> {
    static WARM: OnceLock<()> = OnceLock::new();
    WARM.get_or_init(|| {
        let mut order: Vec<usize> = (0..CFGS.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(CFGS[i].halls * CFGS[i].racks * CFGS[i].rows));
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..3 {
                std::thread::Builder::new()
                    .stack_size(16 << 20)
                    .spawn_scoped(scope, || loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&index) = order.get(at) else { break };
                        built(index);
                    })
                    .unwrap();
            }
        });
    });
    (0..CFGS.len()).map(built)
}

fn without_cables_of_ends(lanes: &[UpLane]) -> Vec<UpLane> {
    lanes.to_vec()
}

// ---- The mapping ----

#[test]
fn every_node_lane_link_equals_the_closed_form() {
    for b in all() {
        let cfg = b.cfg;
        assert_eq!(b.nodes.len(), cfg.node_lanes(), "{cfg:?}: 32 lanes a node");
        assert_eq!(b.nodes, expected_node_lanes(&cfg), "{cfg:?}");
    }
}

#[test]
fn every_uplink_lane_equals_the_closed_form() {
    for b in all() {
        let cfg = b.cfg;
        assert_eq!(
            b.ups.len(),
            cfg.uplink_lanes(),
            "{cfg:?}: leaves * D up faces * 4 lanes"
        );
        assert_eq!(
            without_cables_of_ends(&b.ups),
            expected_up_lanes(&cfg),
            "{cfg:?}"
        );
    }
}

/// The block design of a staged build (the term track's input): no flat model, no instance list.
fn blocks_of(
    dir: &Path,
) -> (
    fabric_verilog::elaborate::BlockDesign,
    fabric_verilog::specification::SpecificationRegistry,
) {
    let project = fabric_verilog::project::Project::load(&dir.join("design.v")).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut elaborator = fabric_verilog::elaborate::Elaborator::default();
    elaborator.limits.timeout = std::time::Duration::from_secs(3600);
    elaborator.limits.max_expansion = 100_000_000;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    (blocks, registry)
}

/// RT-ARCH-814 step 4b.5a: on every reduced build, the lane links composed from the cable
/// segments and the passive wiring of the term track are the closed form, lane by lane, and
/// equal the archive build's lanes.
#[test]
fn the_composed_lane_links_equal_the_closed_form_on_every_reduced_build() {
    for b in all() {
        let cfg = b.cfg;
        let (blocks, registry) = blocks_of(b.dir.path());
        let cx = fabric_engine::build::BuildCx::new(&blocks, &registry).unwrap();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let composed = fabric_engine::build::expand::expand_rows(&model).unwrap();
        assert_eq!(
            node_lanes(&cfg, &composed),
            expected_node_lanes(&cfg),
            "{cfg:?}"
        );
        assert_eq!(
            up_lanes(&cfg, &composed),
            expected_up_lanes(&cfg),
            "{cfg:?}"
        );
        assert_eq!(
            composed.connections.len(),
            b.compiled.fabric.connections.len()
        );
        assert_eq!(
            composed.connectors.len(),
            b.compiled.fabric.connectors.len()
        );
    }
}

#[test]
fn each_nodes_lanes_are_on_distinct_planes_and_each_leaf_has_one_lane_from_every_node() {
    for b in all() {
        let cfg = b.cfg;
        let mut planes: BTreeMap<(usize, usize, usize, usize), BTreeSet<usize>> = BTreeMap::new();
        let mut leaves: BTreeMap<(usize, usize, usize), Vec<(usize, usize, usize)>> =
            BTreeMap::new();
        for l in &b.nodes {
            assert!(planes
                .entry((l.hall, l.row, l.rack, l.node))
                .or_default()
                .insert(l.plane));
            leaves
                .entry((l.hall, l.row, l.plane))
                .or_default()
                .push((l.rack, l.node, l.leaf_face));
        }
        assert_eq!(planes.len(), cfg.nodes(), "{cfg:?}");
        assert!(
            planes.values().all(|p| p.len() == 32),
            "{cfg:?}: 32 lanes on 32 distinct planes"
        );
        assert_eq!(leaves.len(), cfg.leaves(), "{cfg:?}");
        for (leaf, from) in &leaves {
            let nodes: BTreeSet<_> = from.iter().map(|(r, n, _)| (*r, *n)).collect();
            assert_eq!(nodes.len(), cfg.racks * NODES, "{cfg:?} {leaf:?}");
            assert_eq!(
                from.len(),
                cfg.racks * NODES,
                "{cfg:?} {leaf:?}: one lane each"
            );
            let mut faces: BTreeMap<usize, usize> = BTreeMap::new();
            for (_, _, f) in from {
                *faces.entry(*f).or_default() += 1;
            }
            assert_eq!(faces.len(), cfg.d(), "{cfg:?} {leaf:?}: D whole faces");
            assert!(faces.values().all(|n| *n == 4), "{cfg:?} {leaf:?}");
        }
    }
}

#[test]
fn the_four_nodes_of_one_shuffle_module_share_a_leaf_face() {
    for b in all() {
        let mut by_face: BTreeMap<(usize, usize, usize, usize), BTreeSet<(usize, usize)>> =
            BTreeMap::new();
        for l in &b.nodes {
            by_face
                .entry((l.hall, l.row, l.plane, l.leaf_face))
                .or_default()
                .insert((l.rack, l.node));
        }
        for (face, nodes) in by_face {
            assert_eq!(nodes.len(), 4, "{:?} {face:?}", b.cfg);
        }
    }
}

// ---- Row end and spines ----

/// The trunk cable of an uplink lane.
fn trunk_of(lane: &UpLane) -> &String {
    lane.cables.iter().find(|c| c.ends_with("/trunk")).unwrap()
}

#[test]
fn a_trunk_carries_two_lanes_from_each_rows_leaf_and_a_face_goes_to_two_trunks() {
    for b in all() {
        let cfg = b.cfg;
        let mut trunks: BTreeMap<&String, Vec<&UpLane>> = BTreeMap::new();
        let mut faces: BTreeMap<(usize, usize, usize, usize), BTreeSet<&String>> = BTreeMap::new();
        for lane in &b.ups {
            trunks.entry(trunk_of(lane)).or_default().push(lane);
            faces
                .entry((lane.hall, lane.row, lane.plane, lane.face))
                .or_default()
                .insert(trunk_of(lane));
        }
        // One trunk per (hall, pair, plane, trunk T of the 2 D).
        assert_eq!(
            trunks.len(),
            cfg.halls * cfg.hp() * PLANES * cfg.tr(),
            "{cfg:?}"
        );
        for (trunk, carried) in &trunks {
            assert_eq!(carried.len(), 4, "{trunk}");
            let rows: BTreeSet<_> = carried.iter().map(|l| l.row).collect();
            assert_eq!(rows.len(), 2, "{trunk}: the two rows of the pair");
            for row in rows {
                assert_eq!(
                    carried.iter().filter(|l| l.row == row).count(),
                    2,
                    "{trunk}"
                );
            }
            let halls: BTreeSet<_> = carried.iter().map(|l| l.spine_hall).collect();
            let spines: BTreeSet<_> = carried.iter().map(|l| (l.spine_hall, l.spine)).collect();
            assert_eq!(
                (halls.len(), spines.len()),
                (1, 1),
                "{trunk}: whole on one face"
            );
            let faces: BTreeSet<_> = carried.iter().map(|l| l.spine_face).collect();
            assert_eq!(faces.len(), 1, "{trunk}: one spine face");
        }
        // A leaf face is two whole trunks (2 + 2 lanes) and reaches min(2, SPINE_HALLS) halls.
        assert_eq!(faces.len(), cfg.leaves() * cfg.d(), "{cfg:?}");
        for (face, t) in faces {
            assert_eq!(t.len(), 2, "{cfg:?} {face:?}");
        }
    }
}

/// Every spine of every build: its faces each used once, by the counts of the closed form.
#[test]
fn every_spine_face_is_used_once_and_spines_are_counted_by_formula() {
    for b in all() {
        let cfg = b.cfg;
        let mut by_spine: BTreeMap<(usize, usize), Vec<&UpLane>> = BTreeMap::new();
        for lane in &b.ups {
            by_spine
                .entry((lane.spine_hall, lane.spine))
                .or_default()
                .push(lane);
        }
        assert_eq!(by_spine.len(), cfg.spines(), "{cfg:?}");
        for h in 0..cfg.spine_halls {
            let count = by_spine.keys().filter(|(sh, _)| *sh == h).count();
            assert_eq!(count, cfg.spines_in_hall(h), "{cfg:?} spine hall {h}");
        }
        for (spine, carried) in &by_spine {
            // Four lanes a face, one face a row pair: lane positions 0 to 3 of each face's trunk.
            assert_eq!(carried.len(), 4 * cfg.faces(), "{cfg:?} {spine:?}");
            let faces: BTreeSet<_> = carried.iter().map(|l| l.spine_face).collect();
            assert_eq!(faces, (0..cfg.faces()).collect(), "{cfg:?} {spine:?}");
            // Each face is the 2 + 2 lanes of one trunk: four distinct leaves' lanes.
            let positions: BTreeSet<_> =
                carried.iter().map(|l| (l.spine_face, l.position)).collect();
            assert_eq!(positions.len(), 4 * cfg.faces(), "{cfg:?} {spine:?}");
            // Every spine carries one plane.
            let planes: BTreeSet<_> = carried.iter().map(|l| l.plane).collect();
            assert_eq!(planes.len(), 1, "{cfg:?} {spine:?}");
        }
        // Per plane and spine hall: CH classes of M spines.
        for plane in 0..PLANES {
            for h in 0..cfg.spine_halls {
                let n = by_spine
                    .iter()
                    .filter(|((sh, _), v)| *sh == h && v[0].plane == plane)
                    .count();
                assert_eq!(n, cfg.spines_per_plane(h), "{cfg:?} plane {plane} hall {h}");
            }
        }
    }
}

/// Spine hall spine index `s` as a function of its plane: `(plane * CH + class) * M + k`.
fn plane_of_spine(cfg: &Cfg, h: usize, s: usize) -> usize {
    s / (cfg.ch(h) * cfg.m())
}

/// The spines of a plane that two row pairs share, by enumeration over the closed form: the
/// spine of each (class, pair) is `up_map`'s. Returns the shared count by spine hall.
fn shared_by_hall(cfg: &Cfg, sets: &[BTreeSet<(usize, usize)>], a: usize, b: usize) -> Vec<usize> {
    let mut by = vec![0; cfg.spine_halls];
    for (h, _) in sets[a].intersection(&sets[b]) {
        by[*h] += 1;
    }
    by
}

/// The spines (spine hall, index) of plane 0 that serve each row pair, by the closed form.
fn plane_sets(cfg: &Cfg) -> Vec<BTreeSet<(usize, usize)>> {
    (0..cfg.pairs())
        .map(|w| {
            let (hall, row) = (w / cfg.hp(), 2 * (w % cfg.hp()));
            (0..cfg.tr())
                .map(|trunk| {
                    let m = up_map(cfg, hall, row, 0, trunk / 2, trunk % 2);
                    assert_eq!(m.trunk, trunk);
                    (m.spine_hall, m.spine)
                })
                .collect()
        })
        .collect()
}

/// The fewest spines two row pairs of different cells share, in each spine hall, by formula: the
/// classes `c < CH(h)` of the one round of the pair of cells, `floor(CH / (C - 1))` at the fewest.
fn cover_min_by_hall(cfg: &Cfg) -> Vec<usize> {
    (0..cfg.spine_halls)
        .map(|h| {
            if cfg.multi() {
                cfg.ch(h) / (cfg.cells() - 1)
            } else {
                cfg.ch(h)
            }
        })
        .collect()
}

fn check_covering(cfg: &Cfg, sets: &[BTreeSet<(usize, usize)>]) {
    let want = cover_min_by_hall(cfg);
    let mut least = vec![usize::MAX; cfg.spine_halls];
    let mut least_total = usize::MAX;
    for a in 0..sets.len() {
        for b in a + 1..sets.len() {
            let by = shared_by_hall(cfg, sets, a, b);
            let same_cell = cfg.multi() && a / cfg.cell() == b / cfg.cell();
            if same_cell || !cfg.multi() {
                // Pairs of one cell (or of a plane that fits one spine) share the spines of every
                // class: all TR of them.
                assert_eq!(by.iter().sum::<usize>(), cfg.tr(), "{cfg:?} pairs {a} {b}");
            }
            assert!(by.iter().sum::<usize>() >= 1, "{cfg:?} pairs {a} {b}");
            for (h, n) in by.iter().enumerate() {
                if cfg.multi() && !same_cell {
                    least[h] = least[h].min(*n);
                }
            }
            if cfg.multi() && !same_cell {
                least_total = least_total.min(by.iter().sum());
            }
        }
    }
    if cfg.multi() {
        assert_eq!(least, want, "{cfg:?}: the fewest shared per spine hall");
        assert!(least_total >= want.iter().sum::<usize>(), "{cfg:?}");
        // Over all pairs of cells, one round each: the minimum total is attained and the sum of the
        // per-hall minima is a lower bound of every pair's total.
        let rounds_total: usize = (0..cfg.spine_halls).map(|h| cfg.ch(h)).sum();
        assert_eq!(rounds_total, cfg.tr());
    }
}

#[test]
fn every_pair_of_row_pairs_of_a_plane_shares_a_spine_with_the_minimum_by_formula() {
    for b in all() {
        let cfg = b.cfg;
        let sets = plane_sets(&cfg);
        check_covering(&cfg, &sets);
        // The build's own spines of plane 0 are the closed form's sets.
        let mut built_sets: Vec<BTreeSet<(usize, usize)>> = vec![BTreeSet::new(); cfg.pairs()];
        for lane in b.ups.iter().filter(|l| l.plane == 0) {
            built_sets[lane.hall * cfg.hp() + lane.row / 2].insert((lane.spine_hall, lane.spine));
        }
        assert_eq!(built_sets, sets, "{cfg:?}");
        for (h, s) in sets.iter().flatten() {
            assert_eq!(plane_of_spine(&cfg, *h, *s), 0);
        }
        eprintln!(
            "hyperscale_fabric covering {cfg:?} cells={} pairs={} min_by_hall={:?}",
            cfg.cells(),
            cfg.pairs(),
            cover_min_by_hall(&cfg)
        );
    }
}

/// The reduced covering builds really have cells: C = 4 and C = 6 (even), three or five rounds,
/// and 2 or 3 spines a class.
#[test]
fn the_covering_builds_have_four_and_six_cells_of_two_row_pairs() {
    let c4 = CFGS[COVER4];
    assert_eq!((c4.multi(), c4.cells(), c4.cell(), c4.m()), (true, 4, 2, 2));
    let c6 = CFGS[COVER6];
    assert_eq!((c6.multi(), c6.cells(), c6.cell(), c6.m()), (true, 6, 2, 3));
    assert!(!CFGS[SH1].multi() && !CFGS[9].multi());
    // 4 cells: 18 classes in one hall; the fewest shared is floor(18 / 3) = 6.
    assert_eq!(cover_min_by_hall(&c4), [6]);
    // 6 cells, two spine halls of 9 classes: floor(9 / 5) = 1 each.
    assert_eq!(cover_min_by_hall(&c6), [1, 1]);
}

/// The full-size plane by the closed form alone (no build): 192 halls, 768 row pairs, 12 cells of
/// 64 row pairs, 540 spines a plane, and two row pairs of different cells share at least 8 spines,
/// 2 in each spine hall; losing a spine hall leaves at least 6.
#[test]
fn the_full_size_plane_covering_by_enumeration_has_its_minimum_by_formula() {
    let cfg = FULL;
    assert_eq!(
        (cfg.pairs(), cfg.cells(), cfg.m(), cfg.faces()),
        (768, 12, 6, 128)
    );
    assert_eq!(
        (0..4).map(|h| cfg.spines_per_plane(h)).collect::<Vec<_>>(),
        [138, 138, 132, 132]
    );
    assert_eq!((0..4).map(|h| cfg.spines_per_plane(h)).sum::<usize>(), 540);
    assert_eq!(cfg.spines(), 17_280);
    assert_eq!(
        (0..4).map(|h| cfg.spines_in_hall(h)).collect::<Vec<_>>(),
        [4416, 4416, 4224, 4224]
    );
    let sets = plane_sets(&cfg);
    let mut least_by_hall = [usize::MAX; 4];
    let mut least_total = usize::MAX;
    let mut least_after_loss = usize::MAX;
    // One representative per cell and offset pair is enough for the cell pairs; enumerate all
    // pairs of the first row pair of each cell against every row pair, and every pair of cells.
    let reps: Vec<usize> = (0..cfg.cells()).map(|c| c * cfg.cell()).collect();
    for (i, &a) in reps.iter().enumerate() {
        for b in 0..sets.len() {
            if b / cfg.cell() == a / cfg.cell() {
                continue;
            }
            let by = shared_by_hall(&cfg, &sets, a, b);
            for h in 0..4 {
                least_by_hall[h] = least_by_hall[h].min(by[h]);
            }
            let total: usize = by.iter().sum();
            least_total = least_total.min(total);
            least_after_loss = least_after_loss.min(total - by.iter().max().unwrap());
        }
        let _ = i;
    }
    assert_eq!(least_by_hall, [2, 2, 2, 2]);
    assert_eq!(least_by_hall.to_vec(), cover_min_by_hall(&cfg));
    assert_eq!(least_total, 8);
    assert_eq!(least_after_loss, 6);
    // Every spine face of every class is one row pair: 128 faces of 64 + 64 row pairs.
    let mut seen: BTreeMap<(usize, usize), BTreeSet<usize>> = BTreeMap::new();
    for w in 0..cfg.pairs() {
        let (hall, row) = (w / cfg.hp(), 2 * (w % cfg.hp()));
        for trunk in 0..cfg.tr() {
            let m = up_map(&cfg, hall, row, 0, trunk / 2, trunk % 2);
            assert!(seen
                .entry((m.spine_hall, m.spine))
                .or_default()
                .insert(m.face));
        }
    }
    assert_eq!(seen.len(), 540);
    assert!(seen.values().all(|faces| faces.len() == 128));
    // Two leaves of a pair share every trunk of the plane: all 90.
    assert_eq!(sets[0].len(), 90);
}

// ---- Counts by formula ----

#[test]
fn the_parts_are_counted_by_formula() {
    for b in all() {
        let cfg = b.cfg;
        let f = &b.compiled.fabric;
        let rows = cfg.halls * cfg.rows;
        let pairs = cfg.pairs();
        // Devices: leaves and spines are the switches, nodes the computers.
        assert_eq!(
            f.switches
                .iter()
                .filter(|s| s.path.ends_with("/leaf"))
                .count(),
            cfg.leaves(),
            "{cfg:?}"
        );
        assert_eq!(
            f.switches
                .iter()
                .filter(|s| s.path.ends_with("/spine"))
                .count(),
            cfg.spines(),
            "{cfg:?}"
        );
        assert_eq!(f.computes.len(), cfg.nodes(), "{cfg:?}");
        // Optics: 4 NICs a node, one per cage; D per leaf; ceil(faces / 2) per spine.
        assert_eq!(
            f.transceivers.len(),
            4 * cfg.nodes() + cfg.leaves() * cfg.d() + cfg.spines() * cfg.ports(),
            "{cfg:?}"
        );
        // Passive parts: 9 shuffle modules a panel, 36 RACKS modules a row; one two-face part per
        // pair, plane and up face; one frame per spine.
        let modules = rows * 36 * cfg.racks;
        let parts = pairs * PLANES * cfg.d();
        let frames = cfg.spines();
        assert_eq!(f.panels.len(), modules + parts + frames, "{cfg:?}");
        // Trays: 4 RACKS panel trays a row; per row pair ER racks of TRAYS trays; the frames are
        // panels mounted in the spine rack, not trays.
        let trays = rows * 4 * cfg.racks + pairs * cfg.er() * cfg.trays_per_eor_rack();
        let tray_equipment = f
            .rack_equipment
            .iter()
            .filter(|e| e.path.ends_with("/tray"))
            .count();
        assert_eq!(tray_equipment, trays, "{cfg:?}");
        // Racks: node racks, 4 leaf racks a row, ER row-end racks a pair, the spine racks.
        let racks = rows * cfg.racks
            + rows * 4
            + pairs * cfg.er()
            + (0..cfg.spine_halls)
                .map(|h| cfg.spine_racks_in_hall(h))
                .sum::<usize>();
        assert_eq!(f.racks.len(), racks, "{cfg:?}");
        // Cables: 18 a node trunk (8 trunks a node rack), 4 patch cables a module, 4 a row-end part
        // (2 patches and 2 trunks) and one patch a spine face.
        let cables = cfg.halls * cfg.rows * cfg.racks * 8 * 18
            + modules * 4
            + parts * 4
            + cfg.spines() * cfg.faces();
        assert_eq!(b.compiled.link_configurations.len(), cables, "{cfg:?}");
        // Lane links: 32 a node, and D * 4 a leaf.
        assert_eq!(b.nodes.len(), cfg.node_lanes());
        assert_eq!(b.ups.len(), cfg.uplink_lanes());
        // Exactly 1:1: as many up lanes as node lanes.
        assert_eq!(cfg.uplink_lanes(), cfg.node_lanes());
    }
}

// ---- Guards ----

fn error_of(dir: &tempfile::TempDir) -> String {
    format!("{:#}", compile(dir.path()).unwrap_err())
}

#[test]
fn dimensions_outside_the_admitted_set_fire_a_named_guard() {
    let base = CFGS[SH1];
    let refused = |cfg: Cfg, guard: &str| {
        let message = error_of(&stage(cfg, |_, t| t));
        assert!(message.contains(guard), "{cfg:?}: {message}");
    };
    refused(
        Cfg { rows: 3, ..base },
        "rt_error_hs_rows_per_hall_must_be_even",
    );
    for racks in [0, 1, 3, 15, 16] {
        refused(
            Cfg { racks, ..base },
            "rt_error_hs_racks_per_row_must_be_even_from_2_to_14",
        );
    }
    refused(
        Cfg {
            spine_halls: 3,
            floors: 3,
            halls: 3,
            ..base
        },
        "rt_error_hs_spine_halls_must_be_1_2_or_4_to_divide_the_four_lanes_of_a_face",
    );
    refused(
        Cfg {
            spine_halls: 8,
            floors: 8,
            halls: 8,
            ..base
        },
        "rt_error_hs_spine_halls_must_be_1_2_or_4_to_divide_the_four_lanes_of_a_face",
    );
    refused(
        Cfg {
            spine_halls: 2,
            ..base
        },
        "rt_error_hs_spine_halls_must_not_exceed_floors",
    );
    refused(
        Cfg {
            halls: 3,
            floors: 2,
            spine_halls: 2,
            ..base
        },
        "rt_error_hs_halls_must_divide_over_floors",
    );
    // More than 16 halls on one floor have no slot around the core: 17 halls on the one floor, in
    // a floor scope, and 34 halls on two floors.
    for (cfg, what) in [
        (Cfg { halls: 17, ..base }, "17 halls on one floor"),
        (
            Cfg {
                halls: 17,
                floor_scope: 1,
                ..base
            },
            "17 halls in a floor scope",
        ),
        (
            Cfg {
                halls: 34,
                floors: 2,
                spine_halls: 2,
                ..base
            },
            "34 halls on two floors",
        ),
    ] {
        let message = error_of(&stage(cfg, |_, t| t));
        assert!(
            message.contains("rt_error_hs_at_most_16_halls_per_floor_around_the_core"),
            "{what}: {message}"
        );
    }
    for faces in [2, 6, 12, 256] {
        refused(
            Cfg {
                spine_faces: faces,
                ..base
            },
            "rt_error_hs_spine_faces_must_be_an_enumerated_frame_size_4_to_128",
        );
    }
    // More row pairs than one spine holds and not a whole number of pairs of cells: 6 halls of one
    // row pair against 4 faces (2 cells of... 6 pairs / 2 = 3 cells, odd).
    refused(
        Cfg {
            halls: 6,
            spine_faces: 4,
            ..base
        },
        "rt_error_hs_halls_must_be_a_multiple_of_32_or_the_plane_must_fit_one_spine",
    );
}

#[test]
fn the_row_end_rack_and_spine_hall_guards_fire_by_name() {
    let base = CFGS[SH1];
    // The row-end rack holds one 1U tray per up face; with fewer units than trays the named guard.
    let dir = stage(base, |name, t| {
        if name == "design.v" {
            assert!(t.contains("RACK_UNITS=48,\n    PARTS"));
            t.replace("RACK_UNITS=48,\n    PARTS", "RACK_UNITS=4,\n    PARTS")
        } else {
            t
        }
    });
    assert!(error_of(&dir).contains("rt_error_hs_row_end_rack_trays_exceed_the_rack_height"));
    // A row-end tray holds 8 parts.
    let dir = stage(base, |name, t| {
        if name == "design.v" {
            t.replace(
                "hs_eor_tray #(.POPULATED(POP)",
                "hs_eor_tray #(.POPULATED(9)",
            )
        } else {
            t
        }
    });
    assert!(error_of(&dir).contains("rt_error_hs_row_end_tray_holds_at_most_8_parts"));
    // The spine's 64 cages: forcing the port count past 64 fires the cage guard.
    let dir = stage(base, |name, t| {
        if name == "design.v" {
            t.replace("    PORTS=(FACES+1)/2,\n    SPR", "    PORTS=65,\n    SPR")
        } else {
            t
        }
    });
    assert!(error_of(&dir).contains("rt_error_hs_spine_cages_exceed_the_64_of_the_switch"));
}

// ---- Checks: membership, reachability, the hop bound, bandwidth ----

/// The model's name of the domain `plane<p>` declared by the scope at `scope` (a path: `/`, `[`,
/// `]` and `:` are percent-encoded).
fn domain_name(scope: &str, plane: usize) -> String {
    let name = format!("{scope}:plane{plane}");
    let mut encoded = String::from("domain:");
    for c in name.chars() {
        match c {
            '/' => encoded.push_str("%2F"),
            '[' => encoded.push_str("%5B"),
            ']' => encoded.push_str("%5D"),
            ':' => encoded.push_str("%3A"),
            c => encoded.push(c),
        }
    }
    encoded
}

/// The scope that holds the site's plane domains: the datacenter above more than one child, else
/// the one child's own.
fn site_scope(cfg: &Cfg) -> String {
    let children = if cfg.multi_floor() {
        cfg.floors
    } else {
        cfg.halls
    };
    if children > 1 {
        "DC".into()
    } else if cfg.multi_floor() {
        if cfg.halls_per_floor() > 1 {
            "DC/multi_floor/floors[0]/level".into()
        } else {
            cfg.hall_path(0)
        }
    } else {
        cfg.hall_path(0)
    }
}

#[test]
fn the_site_plane_domains_hold_every_nic_lane_of_their_plane_once() {
    for b in all() {
        let cfg = b.cfg;
        let domains = &b.compiled.fabric.required_reachability_domains;
        let names: BTreeSet<&str> = domains.keys().map(String::as_str).collect();
        let want: BTreeSet<String> = (0..PLANES)
            .map(|p| domain_name(&site_scope(&cfg), p))
            .collect();
        assert_eq!(names, want.iter().map(String::as_str).collect(), "{cfg:?}");
        // The members of plane P: lane y of face f of node n of rack r of every row, with
        // 4 f + o = P, o = (i + y) mod 4, i = (2 (r mod 2) + n) mod 4.
        let mut expected: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for hall in 0..cfg.halls {
            for row in 0..cfg.rows {
                for r in 0..cfg.racks {
                    for n in 0..NODES {
                        for f in 0..8 {
                            for y in 0..4 {
                                let m = node_map(&cfg, r, n, f, y);
                                expected.entry(m.plane).or_default().insert(format!(
                                    "{}/computers[{n}]/unit/n{f}_{y}",
                                    cfg.node_rack_path(hall, row, r)
                                ));
                            }
                        }
                    }
                }
            }
        }
        let mut seen = BTreeSet::new();
        for (name, members) in domains {
            let plane: usize = name.rsplit("plane").next().unwrap().parse().unwrap();
            assert_eq!(
                members.len(),
                cfg.nodes(),
                "{cfg:?} {name}: one lane a node"
            );
            let got: BTreeSet<String> = members.iter().cloned().collect();
            assert_eq!(got.len(), members.len());
            assert_eq!(got, expected[&plane], "{cfg:?} {name}");
            for pin in members {
                assert!(seen.insert(pin.clone()), "{pin} in two domains");
            }
        }
        assert_eq!(seen.len(), 32 * cfg.nodes());
    }
}

/// The datacenter block's bounds with the hop bound replaced.
fn with_hop_bound(cfg: Cfg, bound: usize) -> tempfile::TempDir {
    stage(cfg, |name, text| {
        if name != "constraints.tcl" {
            return text;
        }
        let from = "RT_MAX_HOP_COUNT 10 $site";
        assert_eq!(text.matches(from).count(), 1);
        text.replace(from, &format!("RT_MAX_HOP_COUNT {bound} $site"))
    })
}

#[test]
fn reachability_passes_and_the_hop_bound_is_leaf_spine_leaf() {
    // Computer to computer is 10 graph edges: 4 links and 3 forwarding devices of two internal
    // hops each. With the bound at 10 the build passes and 9 is refused, for each plane.
    for index in [SH1, SH2] {
        let cfg = CFGS[index];
        compile(with_hop_bound(cfg, 10).path()).unwrap();
        let error = error_of(&with_hop_bound(cfg, 9));
        assert!(
            error.contains("is 10 graph-edge hops, exceeding 9"),
            "{cfg:?}: {error}"
        );
    }
}

#[test]
fn bandwidth_is_exactly_one_to_one_and_a_missing_lane_is_refused() {
    // The script bounds every leaf at 1:1 (RT_BANDWIDTH_DOWNLINKS 4 D lanes, RT_BANDWIDTH_UPLINKS
    // 4 D lanes, RT_MAX_OVERSUBSCRIPTION 1 1): the fixture builds. With one up lane left out the
    // bound is exceeded and the build is refused.
    let cfg = CFGS[SH1];
    let script = fs::read_to_string(fixture().join("constraints.tcl")).unwrap();
    assert!(script.contains("RT_MAX_OVERSUBSCRIPTION {1 1}"));
    let error = error_of(&stage(cfg, |name, text| {
        if name != "constraints.tcl" {
            return text;
        }
        let from = "set up {}\n        for {set k 0} {$k<4*$faces} {incr k}";
        assert_eq!(text.matches(from).count(), 1);
        text.replace(
            from,
            "set up {}\n        for {set k 0} {$k<4*$faces-1} {incr k}",
        )
    }));
    assert!(
        error.contains("exceed aggregate bandwidth bounds"),
        "{error}"
    );
}

// ---- Layout rule for the trunk stock ----

/// The total cable length of a lane link (decisions 30 and 38): each cable of the lane link the
/// length its configuration carries, in nanometres.
fn cable_length_nm(
    links: &BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable>,
    cables: &BTreeSet<String>,
) -> u64 {
    cables
        .iter()
        .map(|c| {
            links
                .get(c)
                .unwrap_or_else(|| panic!("no cable configuration for {c}"))
                .length_nm
                .unwrap_or_else(|| panic!("{c} has no length"))
        })
        .sum()
}

/// Latency on a plane is the same from every hall: every leaf-to-spine lane link of a plane has the
/// same total cable length, patch + trunk + spine patch = 15 m + the one trunk stock + 15 m = 205
/// m, the same on every plane; every node-to-leaf lane link is 15 m + 1.5 m.
fn assert_equal_lane_lengths(
    links: &BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable>,
    ups: &[UpLane],
    nodes: &[NodeLane],
) {
    let want = (EOR_PATCH_MM + TRUNK_MM + FRAME_PATCH_MM) * 1_000_000;
    assert_eq!(want, 205_000_000_000);
    assert!(!ups.is_empty());
    let mut by_plane: BTreeMap<usize, BTreeSet<u64>> = BTreeMap::new();
    for lane in ups {
        assert_eq!(
            lane.cables.len(),
            3,
            "{lane:?}: patch, trunk and spine patch"
        );
        by_plane
            .entry(lane.plane)
            .or_default()
            .insert(cable_length_nm(links, &lane.cables));
    }
    assert_eq!(by_plane.len(), PLANES);
    for (plane, lengths) in by_plane {
        assert_eq!(lengths, BTreeSet::from([want]), "plane {plane}");
    }
    let near = (NODE_TRUNK_MM + PANEL_PATCH_MM) * 1_000_000;
    assert_eq!(near, 16_500_000_000);
    for lane in nodes {
        assert_eq!(cable_length_nm(links, &lane.cables), near, "{lane:?}");
    }
}

#[test]
fn every_leaf_to_spine_lane_link_of_a_plane_has_the_same_total_cable_length() {
    // On every reduced build: 15 m + 175 m + 15 m = 205 m, whatever the hall, floor, row, leaf, up
    // face, lane, spine hall, spine or face.
    for b in all() {
        assert_equal_lane_lengths(&b.compiled.link_configurations, &b.ups, &b.nodes);
    }
}

/// The one trunk stock and the cable roles are what the design instantiates.
#[test]
fn the_cable_stocks_are_one_length_per_role() {
    let b = built(SH1);
    let length = |suffix: &str| -> BTreeSet<Option<u64>> {
        b.compiled
            .link_configurations
            .iter()
            .filter(|(name, _)| name.ends_with(suffix))
            .map(|(_, link)| link.length_nm)
            .collect()
    };
    assert_eq!(
        length("/trunks[0]/trunk"),
        BTreeSet::from([Some(TRUNK_MM * 1_000_000)])
    );
    assert_eq!(
        length("/patches[0]/patch"),
        BTreeSet::from([Some(EOR_PATCH_MM * 1_000_000)])
    );
    assert_eq!(
        length("/faces[0]/patch"),
        BTreeSet::from([Some(FRAME_PATCH_MM * 1_000_000)])
    );
    assert_eq!(
        length("/legs[0]/patch"),
        BTreeSet::from([Some(PANEL_PATCH_MM * 1_000_000)])
    );
    assert_eq!(
        length("/cables[0]/cable"),
        BTreeSet::from([Some(NODE_TRUNK_MM * 1_000_000)])
    );
    // The trunk stock covers the worst run with at least 10 percent margin: 154,500 mm of run.
    assert!(TRUNK_MM * 100 >= 110 * 154_500);
}

// ---- The building ----

/// One hall of a build as the model places it: the origin of its own frame and its turn.
struct PlacedHall {
    floor_mm: f64,
    origin: [f64; 2],
    turn: f64,
}

impl PlacedHall {
    /// A point (x, z) of the hall's own frame in the floor's frame: the frame is "turn, then move",
    /// and a turn of t degrees counter-clockwise from above takes (x, z) to
    /// (x cos t + z sin t, -x sin t + z cos t).
    fn world(&self, x: f64, z: f64) -> [f64; 2] {
        let t = self.turn.to_radians();
        [
            (self.origin[0] + x * t.cos() + z * t.sin()).round(),
            (self.origin[1] - x * t.sin() + z * t.cos()).round(),
        ]
    }
}

/// The halls of a build: from the position of the first row-end rack (rack 0 of pair 0 stands at
/// `x = (RACKS + 4) 600`, `z = 0` of the hall's frame), after checking that every other row-end
/// rack of the hall is consistent with that one frame.
fn placed_halls(cfg: &Cfg, fabric: &fabric_model::FabricDef) -> Vec<PlacedHall> {
    let mut racks: BTreeMap<(usize, usize, usize), (f64, [f64; 3])> = BTreeMap::new();
    for r in &fabric.racks {
        if !(r.id.contains("/pairs[") && r.id.contains("/racks[") && r.id.ends_with("/rack")) {
            continue;
        }
        let p = r
            .position_3d
            .unwrap_or_else(|| panic!("{} has no position", r.id));
        let key = (
            hall_of(cfg, &r.id),
            num(&r.id, "pairs["),
            num(&r.id, "/racks["),
        );
        let turn = r.rotation_udeg.unwrap_or(0) as f64 / 1e6;
        racks.insert(key, (turn, [p.x * 1000.0, p.y * 1000.0, p.z * 1000.0]));
    }
    assert_eq!(racks.len(), cfg.halls * cfg.hp() * cfg.er());
    (0..cfg.halls)
        .map(|hall| {
            let (turn, at) = racks[&(hall, 0, 0)];
            let t = turn.to_radians();
            let reduced = ((cfg.racks + 4) * 600) as f64;
            let placed = PlacedHall {
                floor_mm: at[1],
                origin: [at[0] - reduced * t.cos(), at[2] + reduced * t.sin()],
                turn,
            };
            let per_row = cfg.er() / 2;
            for q in 0..cfg.hp() {
                for e in 0..cfg.er() {
                    let (rack_turn, rack_at) = racks[&(hall, q, e)];
                    assert_eq!(rack_turn, turn);
                    let x = ((cfg.racks + 4 + e % per_row) * 600) as f64;
                    let z = ((2 * q + e / per_row) * 2400) as f64;
                    let [wx, wz] = placed.world(x, z);
                    assert!(
                        (rack_at[0] - wx).abs() <= 1.0 && (rack_at[2] - wz).abs() <= 1.0,
                        "hall {hall} pair {q} rack {e}"
                    );
                    assert_eq!(rack_at[1], at[1]);
                }
            }
            placed
        })
        .collect()
}

/// The slot table of the building: slot `(i, j)` of a 5 x 5 grid of slots 15,000 mm by 26,000 mm
/// centred at `(15000 (i - 2), 26000 (j - 2))`; hall `h` clockwise from the north-west corner.
fn slot_cell(h: usize) -> (i64, i64) {
    let h = h as i64;
    match h {
        0..=4 => (h, 0),
        5..=7 => (4, h - 4),
        8..=12 => (12 - h, 4),
        _ => (0, 16 - h),
    }
}

/// The origin of hall `h` of a floor and its turn: centred in its slot, "turn, then move".
fn slot_frame(h: usize) -> ([f64; 2], f64) {
    let (i, j) = slot_cell(h);
    let (cx, cz) = ((15_000 * (i - 2)) as f64, (26_000 * (j - 2)) as f64);
    if i <= 2 {
        ([cx - 4800.0, cz - 9600.0], 0.0)
    } else {
        ([cx + 4800.0, cz + 9600.0], 180.0)
    }
}

/// A floor of 16 halls (one floor, rows and racks reduced: the building does not depend on
/// them), then the whole building by formula. The hall's frame is read from the built model, the
/// full-size row-end racks (10 node racks: positions 14 and 15 of each of the 8 rows, 0.6 m by
/// 2.4 m each) are placed by formula along it, and the run is `|x| + |z|` to the centre of the
/// core, plus the vertical leg to the spine hall's floor, plus the run inside the spine hall.
#[test]
fn the_building_is_the_slot_grid_and_its_worst_run_is_below_the_one_trunk_stock_with_its_margin() {
    let cfg = cfg(16, 1, 1, 2, 2, 0, 128);
    let dir = stage(cfg, |_, t| t);
    let compiled = compile(dir.path()).unwrap();
    let halls = placed_halls(&cfg, &compiled.fabric);
    // Each hall's frame is the slot table's, with its turn: the 7 halls east of the centre line
    // (i >= 3) are turned a half turn.
    for (h, placed) in halls.iter().enumerate() {
        let (origin, turn) = slot_frame(h);
        assert_eq!(placed.origin, origin, "hall {h}");
        assert_eq!(placed.turn, turn, "hall {h}");
        assert_eq!(placed.floor_mm, 0.0);
    }
    assert_eq!(halls.iter().filter(|h| h.turn == 180.0).count(), 7);
    // Geometry: the hall is 16 rack positions by 8 rows = 9,600 mm by 19,200 mm, in a slot of
    // 15,000 by 26,000 mm; the 5 x 5 grid is 75 m by 130 m and the core (the middle 3 x 3
    // slots) 45 m by 78 m. Each hall is centred in its slot, 2,700 mm clear at each side and
    // 3,400 mm at the ends, and no two halls overlap and none enters the core.
    let (hx, hz) = (16 * 600, 8 * 2400);
    assert_eq!((hx, hz), (9600, 19_200));
    assert_eq!(
        (5 * 15_000, 5 * 26_000, 3 * 15_000, 3 * 26_000),
        (75_000, 130_000, 45_000, 78_000)
    );
    let mut boxes = Vec::new();
    for (h, placed) in halls.iter().enumerate() {
        let corners = [
            placed.world(0.0, 0.0),
            placed.world(hx as f64, 0.0),
            placed.world(0.0, hz as f64),
            placed.world(hx as f64, hz as f64),
        ];
        let (x0, x1) = (
            corners.iter().map(|c| c[0]).fold(f64::MAX, f64::min),
            corners.iter().map(|c| c[0]).fold(f64::MIN, f64::max),
        );
        let (z0, z1) = (
            corners.iter().map(|c| c[1]).fold(f64::MAX, f64::min),
            corners.iter().map(|c| c[1]).fold(f64::MIN, f64::max),
        );
        let (i, j) = slot_cell(h);
        let (cx, cz) = ((15_000 * (i - 2)) as f64, (26_000 * (j - 2)) as f64);
        assert_eq!((x0 + x1) / 2.0, cx, "hall {h} centred in x");
        assert_eq!((z0 + z1) / 2.0, cz, "hall {h} centred in z");
        assert_eq!((x1 - x0, z1 - z0), (9600.0, 19_200.0));
        assert!(
            x0 >= cx - 7500.0 && x1 <= cx + 7500.0 && z0 >= cz - 13_000.0 && z1 <= cz + 13_000.0,
            "hall {h} inside its slot"
        );
        assert!(
            x1 <= -22_500.0 || x0 >= 22_500.0 || z1 <= -39_000.0 || z0 >= 39_000.0,
            "hall {h} outside the core"
        );
        for other in &boxes {
            let (a0, a1, b0, b1): (f64, f64, f64, f64) = *other;
            assert!(
                x1 <= a0 || x0 >= a1 || z1 <= b0 || z0 >= b1,
                "hall {h} overlaps"
            );
        }
        boxes.push((x0, x1, z0, z1));
    }
    // The row-end face (the hall's +x side, 19,200 mm long) of every hall looks toward the centre
    // line: the turned halls (east) face west.
    for (h, placed) in halls.iter().enumerate() {
        let a = placed.world(hx as f64, 0.0);
        let b = placed.world(hx as f64, hz as f64);
        assert_eq!(a[0], b[0], "hall {h}: the face is a line of constant x");
        let (i, _) = slot_cell(h);
        let c = placed.world((hx / 2) as f64, (hz / 2) as f64)[0];
        if i <= 2 {
            assert!(a[0] > c, "hall {h} faces east");
        } else {
            assert!(a[0] < c, "hall {h} faces west");
        }
    }
    // The run from a row-end rack to the centre of the core. Full-size hall: 10 node racks, 4 leaf
    // racks, then 2 row-end racks per row at positions 14 and 15 (centres (k + 1/2) 600 and
    // (row + 1/2) 2400 in the hall's frame), 8 rows. Computed over the 16 halls.
    let (mut best, mut worst, mut sum, mut count) = (i64::MAX, 0i64, 0i64, 0i64);
    for placed in &halls {
        for row in 0..8 {
            for k in [14, 15] {
                let [x, z] = placed.world((k * 600 + 300) as f64, (row * 2400 + 1200) as f64);
                let run = x.abs() as i64 + z.abs() as i64;
                best = best.min(run);
                worst = worst.max(run);
                sum += run;
                count += 1;
            }
        }
    }
    assert_eq!(count, 16 * 8 * 2);
    // Best 26.7 m, worst 86.5 m (the north-west hall, row 0), mean 58.95 m: the plan's horizontal
    // figures of its building table.
    assert_eq!(best, 26_700);
    assert_eq!(worst, 86_500);
    eprintln!("horizontal run best={best} worst={worst} sum={sum} count={count}");
    assert_eq!(sum, 15_091_200);
    assert_eq!(sum * 1000 / count, 58_950_000);
    // The mean run: 58,950 mm horizontal + 740,000 / 48 mm of vertical leg + 16,500 mm inside the
    // spine hall (half of the worst 33,000) is 90.9 m, the plan's building table.
    let mean = sum as f64 / count as f64 + 740_000.0 / 48.0 + 16_500.0;
    assert_eq!((mean / 100.0).round() as i64, 909);
}

/// The vertical building: floors 5 m apart and the spine halls on the centre floors, 4 to 7 of 12.
/// 12 halls on 12 floors with 4 spine halls (rows and racks reduced).
#[test]
fn the_spine_halls_stand_in_the_core_on_the_centre_floors_and_the_run_is_154_5_m() {
    let cfg = cfg(12, 12, 4, 2, 2, 0, 128);
    let dir = stage(cfg, |_, t| t);
    let compiled = compile(dir.path()).unwrap();
    // Floors are 5 m apart: hall 0 of floor f stands at y = 5000 f.
    let racks: Vec<_> = compiled
        .fabric
        .racks
        .iter()
        .filter(|r| r.id.contains("/pairs[0]/racks[0]/rack"))
        .collect();
    assert_eq!(racks.len(), 12);
    for r in racks {
        let f = num(&r.id, "floors[");
        assert_eq!(
            r.position_3d.unwrap().y * 1000.0,
            5000.0 * f as f64,
            "{}",
            r.id
        );
    }
    // Spine hall s is on floor (FLOORS - SPINE_HALLS) div 2 + s = 4 + s, centred on the core.
    for s in 0..4 {
        let first = compiled
            .fabric
            .racks
            .iter()
            .find(|r| r.id == format!("DC/spine_halls[{s}]/hall/racks[0]/rack"))
            .unwrap();
        let racks = cfg.spine_racks_in_hall(s);
        let (cols, lines) = (racks.min(46), racks.div_ceil(46));
        let p = first.position_3d.unwrap();
        assert_eq!(
            [p.x * 1000.0, p.y * 1000.0, p.z * 1000.0],
            [
                -((cols * 600 / 2) as f64),
                (5000 * cfg.spine_floor(s)) as f64,
                -((lines * 2400 / 2) as f64)
            ],
            "spine hall {s}"
        );
        assert_eq!(cfg.spine_floor(s), 4 + s);
    }
    // The full-size spine hall: 4,416 spines at 6 to a 48U rack (2U switch and 6U frame of 128
    // positions) are 736 racks in 16 rows of 46, 27.6 m by 38.4 m, so the run inside is at most
    // half of each side, 13.8 + 19.2 = 33 m.
    assert_eq!(
        (FULL.frame_size(), FULL.frame_units(), FULL.spr()),
        (128, 6, 6)
    );
    assert_eq!(FULL.spine_racks_in_hall(0), 736);
    assert_eq!(
        (
            736usize.div_ceil(46),
            46 * 600,
            736usize.div_ceil(46) * 2400
        ),
        (16, 27_600, 38_400)
    );
    let in_core = 46 * 600 / 2 + 16 * 2400 / 2;
    assert_eq!(in_core, 33_000);
    // The vertical legs: floors 0 to 11 against spine floors 4 to 7: the worst is 35 m, the mean
    // is 15.4 m (the plan's building table).
    let legs: Vec<i64> = (0..12)
        .flat_map(|f| (4..8).map(move |s| 5000 * (f as i64 - s as i64).abs()))
        .collect();
    assert_eq!(*legs.iter().max().unwrap(), 35_000);
    assert_eq!(legs.iter().sum::<i64>(), 740_000);
    assert_eq!(legs.len(), 48);
    // The worst run: the horizontal worst 86.5 m + 35 m + 33 m = 154.5 m; one trunk stock of
    // 175 m leaves 20.5 m (13.3 percent); the leaf-to-spine path is 15 + 175 + 15 = 205 m, 295 m
    // inside the 500 m reach.
    let worst = 86_500 + 35_000 + in_core;
    assert_eq!(worst, 154_500);
    assert!(TRUNK_MM as i64 > worst);
    assert_eq!(TRUNK_MM as i64 - worst, 20_500);
    assert!((TRUNK_MM as i64 - worst) * 100 >= 13 * worst);
    assert_eq!(EOR_PATCH_MM + TRUNK_MM + FRAME_PATCH_MM, 205_000);
    assert_eq!(500_000 - 205_000, 295_000);
    // Stocks come in steps of 25 m: 154.5 m with at least 10 percent is 175 m.
    assert_eq!((worst * 110 / 100 + 24_999) / 25_000 * 25_000, 175_000);
}

#[test]
fn a_ring_building_leaves_the_lane_links_and_the_equal_lengths_unchanged() {
    // Decision 31: the hall term is placed by its parent, and the placement is a choice of the
    // design. The same fixture with the round ring's frames (non-quarter turns: six halls on one
    // floor turned 60 degrees each; four halls on two floors turned 180) builds the same wiring:
    // every lane link equals the closed form and has the same total length.
    for cfg in [cfg(6, 1, 1, 2, 2, 0, 128), cfg(4, 2, 2, 2, 2, 0, 128)] {
        let dir = stage(cfg, |name, text| {
            if name == "constraints.tcl" {
                ring_script(&text)
            } else {
                text
            }
        });
        let compiled = compile(dir.path()).unwrap();
        // The ring is in force: the halls are turned by multiples of 360 / n degrees.
        let turns: BTreeSet<i64> = compiled
            .fabric
            .racks
            .iter()
            .filter_map(|r| r.rotation_udeg)
            .collect();
        let per_floor = cfg.halls_per_floor() as i64;
        let want: BTreeSet<i64> = (1..per_floor)
            .map(|k| 360_000_000 * k / per_floor)
            .collect();
        assert_eq!(turns, want, "{cfg:?}");
        let nodes = node_lanes(&cfg, &compiled.fabric);
        let ups = up_lanes(&cfg, &compiled.fabric);
        assert_eq!(nodes, expected_node_lanes(&cfg), "{cfg:?}");
        assert_eq!(ups, expected_up_lanes(&cfg), "{cfg:?}");
        assert_equal_lane_lengths(&compiled.link_configurations, &ups, &nodes);
    }
}

// ---- One hall at the full hall dimensions ----

/// The lane checks of the reduced builds on one built design: the closed form, the equal
/// lengths, the term-track composition law on every connection, one lane from every node to every
/// leaf, every spine face once, the plane domains.
fn check_built_lane_by_lane(cfg: Cfg) {
    let started = std::time::Instant::now();
    // HS_XL_DROP=<RT_property>[,<RT_property>...] removes those clauses from the script, to attribute the cost of the
    // per-plane bounds on the cluster; the default keeps every bound.
    let drop = std::env::var("HS_XL_DROP").ok();
    let dir = stage(cfg, |name, text| match (&drop, name) {
        (Some(property), "constraints.tcl") => text
            .lines()
            .filter(|l| !property.split(',').any(|p| l.contains(p)))
            .map(|l| format!("{l}\n"))
            .collect(),
        _ => text,
    });
    let compiled = compile(dir.path()).unwrap();
    let compile_seconds = started.elapsed().as_secs_f64();
    let nodes = node_lanes(&cfg, &compiled.fabric);
    let ups = up_lanes(&cfg, &compiled.fabric);
    assert_eq!(nodes.len(), cfg.node_lanes(), "32 lanes a node");
    assert_eq!(ups.len(), cfg.uplink_lanes(), "leaves * D * 4");
    assert_eq!(nodes, expected_node_lanes(&cfg), "{cfg:?}");
    assert_eq!(ups, expected_up_lanes(&cfg), "{cfg:?}");
    // Decision 30: every lane link of a plane has the same total cable length.
    assert_equal_lane_lengths(&compiled.link_configurations, &ups, &nodes);
    // Law 2 (RT-ARCH-814 step 4b.5a): every one of these lane links, and every other connection
    // of the built model, composes from the cable segments of the term track, through its cables,
    // to the flat model's other end.
    let law = std::time::Instant::now();
    let (blocks, registry) = blocks_of(dir.path());
    let cx = fabric_engine::build::BuildCx::new(&blocks, &registry).unwrap();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let expanded = fabric_engine::build::expand::expand_rows(&model).unwrap();
    assert_eq!(
        expanded.connections.len(),
        compiled.fabric.connections.len()
    );
    assert_eq!(expanded.connectors.len(), compiled.fabric.connectors.len());
    assert!(expanded.connections.len() >= nodes.len() + ups.len());
    eprintln!(
        "hyperscale_fabric {cfg:?} term_expand connections={} connectors={} seconds={:.1}",
        expanded.connections.len(),
        expanded.connectors.len(),
        law.elapsed().as_secs_f64()
    );
    let mut spines: BTreeMap<(usize, usize), BTreeSet<usize>> = BTreeMap::new();
    for lane in &ups {
        spines
            .entry((lane.spine_hall, lane.spine))
            .or_default()
            .insert(lane.spine_face);
    }
    assert_eq!(spines.len(), cfg.spines());
    assert!(spines.values().all(|faces| faces.len() == cfg.faces()));
    let domains = &compiled.fabric.required_reachability_domains;
    assert_eq!(domains.len(), PLANES);
    assert!(domains.values().all(|m| m.len() == cfg.nodes()));
    eprintln!(
        "hyperscale_fabric {cfg:?} compile_seconds={compile_seconds:.1} lanes={} spines={} total_seconds={:.1}",
        nodes.len() + ups.len(),
        spines.len(),
        started.elapsed().as_secs_f64()
    );
}

/// The seconds and MiB the one-hall body may take (compile, every lane, Law 2 and the route law):
/// the bounds of ticket RT-ARCH-814, "The 200MW and full-hall engine tests in the normal suite".
// Measured on epyc in the engine suite helper (f374828a): 155.7 s, 10,301 MiB. MiB: 1.5 times,
// rounded up to 256. Seconds, RT-ARCH-915: no in-suite figure of this test alone (its shard holds 87
// tests), so 4 x 155.7 s (epyc, in the suite of f374828a) = 622.8 s, rounded up: the bound holds on
// the slower node under load.
const FULL_HALL_SECONDS: f64 = 650.0;
const FULL_HALL_MIB: u64 = 15616;

/// One hall at the full hall dimensions (8 rows x 10 racks x 18 nodes, D = 45) built flat, every
/// lane checked against the closed form, Law 2 and the route law against the flat model. A plain
/// test of the normal suite. The two-hall form of it (two floors, two spine halls) is not run any
/// more: the flat side of its shape is `CFGS[1]` and `CFGS[4]` (two halls on two floors with two
/// spine halls, `the_composed_lane_links_equal_the_closed_form_on_every_reduced_build`), and
/// its full-size closed form is S9 to S11 of the full 2GW term oracle
/// (`hyperscale_2gw_full_scale_matches_its_source`).
#[test]
fn one_full_dimension_hall_equals_the_closed_form_lane_by_lane() {
    let name =
        "verilog_hyperscale_fabric::one_full_dimension_hall_equals_the_closed_form_lane_by_lane";
    let Some(cost) = isolated::run(name, || {
        check_built_lane_by_lane(cfg(1, 1, 1, 8, 10, 0, 128))
    }) else {
        return;
    };
    eprintln!(
        "one_full_dimension_hall: {:.1} s, peak {} MiB (bounds {FULL_HALL_SECONDS} s, {FULL_HALL_MIB} MiB)",
        cost.seconds, cost.peak_mib
    );
    assert!(
        cost.seconds < FULL_HALL_SECONDS,
        "took {:.1} s (bound {FULL_HALL_SECONDS} s)",
        cost.seconds
    );
    assert!(
        cost.peak_mib < FULL_HALL_MIB,
        "peaked at {} MiB (bound {FULL_HALL_MIB} MiB)",
        cost.peak_mib
    );
}
