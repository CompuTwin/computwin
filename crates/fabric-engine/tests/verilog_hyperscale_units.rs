#![cfg(feature = "verilog")]
//! The 2 GW striped-row fixture (RT-ARCH-814 step 4b.3i), failure units, whole-fabric
//! `materialize`, the optical, fiber, polarity, latency and spread checks, the mutations and the
//! totals of the full design, verified by analysis against `support/hyperscale_closed_form.rs`:
//! every figure below is a formula of the dimensions, never a program output. No saved expansion is
//! read. The lane-by-lane closed forms of the node side and the uplinks are `verilog_hyperscale_fabric`.
//!
//! Builds (all reduced, all through the flat path):
//! * `A`: 2 halls on 2 floors, 2 spine halls, 2 rows of 2 racks, a plane on one spine (faces 2,
//!   frame 2);
//! * `B`: 8 halls on 4 floors, 4 spine halls, 2 rows of 2 racks, spine faces 4 (cells of 2 row
//!   pairs, 8 pairs a plane: C = 4 cells, 2 spines a class: the covering of the circle method);
//! * `M(r)`: 1 hall, 2 rows of `r` racks.
#[path = "support/hyperscale_closed_form.rs"]
mod closed_form;
use closed_form::*;

use fabric_model::latency::LatencyState;
use fabric_model::optical::{
    ConstraintMode, FiberGrade, FiberState, LinkState, OpticalBudgets, PolarityState,
};
use serde_json::{json, Value};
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

const A: Cfg = Cfg {
    halls: 2,
    floors: 2,
    spine_halls: 2,
    rows: 2,
    racks: 2,
    floor_scope: 0,
    spine_faces: 128,
};
const B: Cfg = Cfg {
    halls: 8,
    floors: 4,
    spine_halls: 4,
    rows: 2,
    racks: 2,
    floor_scope: 0,
    spine_faces: 4,
};

fn m(racks: usize) -> Cfg {
    Cfg {
        halls: 1,
        floors: 1,
        spine_halls: 1,
        rows: 2,
        racks,
        floor_scope: 0,
        spine_faces: 128,
    }
}

// ---- Staging ----

/// The fixture staged with `cfg`; `text` may rewrite a source by file name, `spec` the
/// specifications.
fn stage(
    cfg: Cfg,
    text: impl Fn(&str, String) -> String,
    spec: impl Fn(&mut Value),
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "components.v", "constraints.tcl"] {
        let t = fs::read_to_string(fixture().join(name)).unwrap();
        fs::write(dir.path().join(name), text(name, t)).unwrap();
    }
    let mut specs: Value =
        serde_json::from_str(&fs::read_to_string(fixture().join("specifications.json")).unwrap())
            .unwrap();
    spec(&mut specs);
    fs::write(
        dir.path().join("specifications.json"),
        text("specifications.json", specs.to_string()),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture().join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = json!({
        "HALLS": cfg.halls, "FLOORS": cfg.floors, "SPINE_HALLS": cfg.spine_halls,
        "ROWS_PER_HALL": cfg.rows, "RACKS_PER_ROW": cfg.racks, "FLOOR_SCOPE": cfg.floor_scope,
        "SPINE_FACES": cfg.spine_faces
    });
    manifest["resource_budgets"] = json!({
        "constraint_seconds": 1800, "resolution_seconds": 1800, "constraint_commands": 5000000,
        "constraint_memory_bytes": 34359738368u64
    });
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

#[derive(Debug)]
struct UnitsModel {
    fabric: fabric_model::FabricDef,
    optical_budgets: fabric_model::optical::OpticalBudgets,
    latency_bounds: fabric_model::latency::LatencyBounds,
}

fn compile_in(dir: &tempfile::TempDir, mode: ConstraintMode) -> anyhow::Result<UnitsModel> {
    use fabric_engine::model_store::physical;
    let archive = tempfile::tempdir()?;
    let has_domains = std::fs::read_to_string(dir.path().join("constraints.tcl"))
        .unwrap_or_default()
        .contains("create_network_domain");
    physical::build_archive_with(
        &dir.path().join("design.v"),
        archive.path(),
        mode,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: !has_domains,
            ..Default::default()
        },
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(UnitsModel {
        fabric: stored.fabric()?,
        optical_budgets: stored.optical_budgets()?,
        latency_bounds: stored
            .latency_bounds()?
            .unwrap_or_else(|| fabric_model::latency::LatencyBounds::none(mode)),
    })
}

fn error_of(dir: &tempfile::TempDir) -> String {
    format!("{:#}", compile_in(dir, ConstraintMode::Strict).unwrap_err())
}

fn strict(
    cfg: Cfg,
    text: impl Fn(&str, String) -> String,
    spec: impl Fn(&mut Value),
) -> UnitsModel {
    compile_in(&stage(cfg, text, spec), ConstraintMode::Strict).unwrap()
}

fn plain(_: &str, t: String) -> String {
    t
}

struct Graph {
    graph: fabric_graph::FabricGraph,
    _dir: tempfile::TempDir,
}

fn graph_of(fabric: &fabric_model::FabricDef) -> Graph {
    let dir = tempfile::tempdir().unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        fabric_graph::TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    fabric_graph::EdgeSink::finish(&mut builder).unwrap();
    let graph = fabric_graph::FabricGraph::open(dir.path()).unwrap();
    Graph { graph, _dir: dir }
}

struct StagedUnits {
    cfg: Cfg,
    _dir: tempfile::TempDir,
    compiled: UnitsModel,
    expected_node: Vec<NodeLane>,
    expected_up: Vec<UpLane>,
}

fn build(cfg: Cfg) -> StagedUnits {
    let dir = stage(cfg, plain, |_| {});
    let compiled = compile_in(&dir, ConstraintMode::Strict).unwrap();
    StagedUnits {
        cfg,
        _dir: dir,
        expected_node: expected_node_lanes(&cfg),
        expected_up: expected_up_lanes(&cfg),
        compiled,
    }
}

fn built_a() -> &'static StagedUnits {
    static CELL: OnceLock<StagedUnits> = OnceLock::new();
    CELL.get_or_init(|| build(A))
}

fn built_b() -> &'static StagedUnits {
    static CELL: OnceLock<StagedUnits> = OnceLock::new();
    CELL.get_or_init(|| build(B))
}

fn graph_a() -> &'static Graph {
    static CELL: OnceLock<Graph> = OnceLock::new();
    CELL.get_or_init(|| graph_of(&built_a().compiled.fabric))
}

fn graph_b() -> &'static Graph {
    static CELL: OnceLock<Graph> = OnceLock::new();
    CELL.get_or_init(|| graph_of(&built_b().compiled.fabric))
}

fn built_m2() -> &'static StagedUnits {
    static CELL: OnceLock<StagedUnits> = OnceLock::new();
    CELL.get_or_init(|| build(m(2)))
}

// ---- Failure units by `--fail-scope` path ----
//
// What a failure takes down: the node lanes and the uplink lanes whose lane link has a failed edge or
// endpoint. The expected set is the closed form's lanes, filtered by the formula of the unit.

struct Lost {
    node: Vec<NodeLane>,
    up: Vec<UpLane>,
}

fn lost_by(
    graph: &Graph,
    fabric: &fabric_model::FabricDef,
    failure: &fabric_graph::FailureSet,
    cfg: &Cfg,
) -> Lost {
    let mut edges = BTreeSet::new();
    for edge in &failure.edges {
        let (a, b) = graph.graph.edge(edge).unwrap().endpoints().unwrap();
        let mut ends = [a.id(), b.id()];
        ends.sort();
        edges.insert(ends);
    }
    let vertex_failed = |path: &str| {
        graph
            .graph
            .vertex_by_path(path)
            .is_some_and(|v| failure.is_vertex_failed(v.index()))
    };
    let mut lost = Lost {
        node: vec![],
        up: vec![],
    };
    for c in &fabric.connections {
        let mut ends = [
            fabric_graph::VertexId::from_path(&c.src_path),
            fabric_graph::VertexId::from_path(&c.dst_path),
        ];
        ends.sort();
        if !(edges.contains(&ends) || vertex_failed(&c.src_path) || vertex_failed(&c.dst_path)) {
            continue;
        }
        lost.node.extend(node_lane_of(cfg, c));
        lost.up.extend(up_lane_of(cfg, c));
    }
    lost.node.sort();
    lost.up.sort();
    lost
}

fn scope(graph: &Graph, b: &StagedUnits, path: &str) -> Lost {
    let unit = graph
        .graph
        .fail_scope(Some(&b.compiled.fabric), path)
        .unwrap();
    lost_by(graph, &b.compiled.fabric, &unit.failure, &b.cfg)
}

/// The expected loss of a unit: the closed form's node lanes and uplink lanes it carries.
fn expect(
    b: &StagedUnits,
    node: impl Fn(&NodeLane) -> bool,
    up: impl Fn(&UpLane) -> bool,
) -> (Vec<NodeLane>, Vec<UpLane>) {
    (
        b.expected_node
            .iter()
            .filter(|l| node(l))
            .cloned()
            .collect(),
        b.expected_up.iter().filter(|l| up(l)).cloned().collect(),
    )
}

fn assert_lost(lost: &Lost, want: (Vec<NodeLane>, Vec<UpLane>), what: &str) {
    assert!(
        lost.node == want.0,
        "{what}: node lanes lost {} against {}",
        lost.node.len(),
        want.0.len()
    );
    assert!(
        lost.up == want.1,
        "{what}: uplink lanes lost {} against {}",
        lost.up.len(),
        want.1.len()
    );
}

fn none_node(_: &NodeLane) -> bool {
    false
}

fn none_up(_: &UpLane) -> bool {
    false
}

fn per_node(lost: &Lost) -> BTreeMap<(usize, usize, usize, usize), usize> {
    lost.node.iter().fold(BTreeMap::new(), |mut acc, l| {
        *acc.entry((l.hall, l.row, l.rack, l.node)).or_default() += 1;
        acc
    })
}

fn per_leaf_down(lost: &Lost) -> BTreeMap<(usize, usize, usize), usize> {
    lost.node.iter().fold(BTreeMap::new(), |mut acc, l| {
        *acc.entry((l.hall, l.row, l.plane)).or_default() += 1;
        acc
    })
}

fn per_leaf_up(lost: &Lost) -> BTreeMap<(usize, usize, usize), usize> {
    lost.up.iter().fold(BTreeMap::new(), |mut acc, l| {
        *acc.entry((l.hall, l.row, l.plane)).or_default() += 1;
        acc
    })
}

/// Build B, hall 5 (floor 2, hall 1 of it), row 1: the units of the node side.
const HALL: usize = 5;
const ROW: usize = 1;

#[test]
fn one_node_cable_fails_one_breakout_of_one_node() {
    let b = built_b();
    // Rack 1, node 7, face 5 (NIC 2, breakout 1): 4 lanes.
    let (rack, node, face) = (1, 7, 5);
    let path = format!(
        "{}/trunks[{face}]/trunk/cables[{node}]/cable",
        b.cfg.node_rack_path(HALL, ROW, rack)
    );
    let lost = scope(graph_b(), b, &path);
    let want = expect(
        b,
        |l| (l.hall, l.row, l.rack, l.node, l.face) == (HALL, ROW, rack, node, face),
        none_up,
    );
    assert_eq!(want.0.len(), 4);
    assert_lost(&lost, want, "node cable");
    // The four lanes are one on each of the four leaves of group 1 of leaf rack 2: planes 20..24.
    assert_eq!(
        per_leaf_down(&lost).keys().map(|k| k.2).collect::<Vec<_>>(),
        (4 * face..4 * face + 4).collect::<Vec<_>>()
    );
    assert!(per_leaf_down(&lost).values().all(|n| *n == 1));
}

#[test]
fn one_trunk_fails_one_breakout_of_every_node_of_its_rack() {
    let b = built_b();
    let (rack, face) = (1, 3);
    let path = format!(
        "{}/trunks[{face}]/trunk",
        b.cfg.node_rack_path(HALL, ROW, rack)
    );
    let lost = scope(graph_b(), b, &path);
    let want = expect(
        b,
        |l| (l.hall, l.row, l.rack, l.face) == (HALL, ROW, rack, face),
        none_up,
    );
    assert_eq!(want.0.len(), NODES * 4);
    assert_lost(&lost, want, "trunk");
    // Every node of the rack loses 4 lanes; each of the 4 leaves of the group loses one per node.
    assert_eq!(per_node(&lost).len(), NODES);
    assert!(per_node(&lost).values().all(|n| *n == 4));
    assert_eq!(per_leaf_down(&lost).len(), 4);
    assert!(per_leaf_down(&lost).values().all(|n| *n == NODES));
}

#[test]
fn one_shuffle_module_fails_four_nodes_one_face_on_four_leaves() {
    let b = built_b();
    let (face, panel, module) = (6, 0, 4);
    let path = format!(
        "{}/panels[{panel}]/tray/slots[{module}]/part",
        b.cfg.group_path(HALL, ROW, face)
    );
    let lost = scope(graph_b(), b, &path);
    let want = expect(
        b,
        |l| {
            let nm = node_map(&b.cfg, l.rack, l.node, l.face, l.lane);
            (l.hall, l.row, l.face, nm.panel, nm.module) == (HALL, ROW, face, panel, module)
        },
        none_up,
    );
    // Module m holds rear positions 4m..4m+4: four nodes by 4 lanes.
    assert_eq!(want.0.len(), 16);
    assert_lost(&lost, want, "shuffle module");
    assert_eq!(per_node(&lost).len(), 4);
    assert!(per_node(&lost).values().all(|n| *n == 4));
    assert_eq!(per_leaf_down(&lost).len(), 4);
    assert!(per_leaf_down(&lost).values().all(|n| *n == 4));
    // Rear positions 16..20 of the panel: rack 0 (q = n), nodes 16 and 17, then rack 1 nodes 0, 1.
    let positions: BTreeSet<_> = lost
        .node
        .iter()
        .map(|l| NODES * (l.rack % 2) + l.node)
        .collect();
    assert_eq!(positions, BTreeSet::from([16, 17, 18, 19]));
}

#[test]
fn one_panel_tray_fails_every_node_of_the_row_one_breakout_and_each_leaf_of_its_group_its_panel_faces(
) {
    let b = built_b();
    let (face, panel) = (2, 0);
    let path = format!("{}/panels[{panel}]/tray", b.cfg.group_path(HALL, ROW, face));
    let lost = scope(graph_b(), b, &path);
    let want = expect(
        b,
        |l| {
            let nm = node_map(&b.cfg, l.rack, l.node, l.face, l.lane);
            (l.hall, l.row, l.face, nm.panel) == (HALL, ROW, face, panel)
        },
        none_up,
    );
    // Two node racks of 18 nodes by 4 lanes.
    assert_eq!(want.0.len(), 2 * NODES * 4);
    assert_lost(&lost, want, "panel tray");
    assert_eq!(per_node(&lost).len(), 2 * NODES);
    // Each of the four leaves loses its 9 panel faces of 4 lanes.
    assert!(per_leaf_down(&lost).values().all(|n| *n == MODULES * 4));
}

#[test]
fn one_patch_group_fails_a_breakout_of_every_node_and_its_four_leaves_uplinks() {
    let b = built_b();
    let face = 5;
    let lost = scope(graph_b(), b, &b.cfg.group_path(HALL, ROW, face));
    let want = expect(
        b,
        |l| (l.hall, l.row, l.face) == (HALL, ROW, face),
        |l| (l.hall, l.row) == (HALL, ROW) && l.plane / 4 == face,
    );
    assert_eq!(want.0.len(), b.cfg.racks * NODES * 4);
    assert_eq!(want.1.len(), 4 * b.cfg.d() * 4);
    assert_lost(&lost, want, "patch group");
    assert_eq!(per_leaf_up(&lost).len(), 4);
    assert!(per_leaf_up(&lost).values().all(|n| *n == b.cfg.d() * 4));
}

#[test]
fn one_leaf_costs_every_node_of_its_row_one_lane_of_thirty_two_and_its_uplinks() {
    let b = built_b();
    let (face, o) = (4, 2);
    let plane = 4 * face + o;
    let path = format!("{}/leaves[{o}]/leaf", b.cfg.group_path(HALL, ROW, face));
    let lost = scope(graph_b(), b, &path);
    let want = expect(
        b,
        |l| (l.hall, l.row, l.plane) == (HALL, ROW, plane),
        |l| (l.hall, l.row, l.plane) == (HALL, ROW, plane),
    );
    assert_eq!(want.0.len(), b.cfg.racks * NODES);
    assert_eq!(want.1.len(), b.cfg.d() * 4);
    assert_lost(&lost, want, "leaf");
    // One lane of every node of the row: a node keeps 31 of its 32.
    assert!(per_node(&lost).values().all(|n| *n == 1));
    assert_eq!(per_node(&lost).len(), b.cfg.racks * NODES);
}

#[test]
fn one_leaf_rack_takes_eight_planes_from_every_node_of_the_row() {
    let b = built_b();
    let k = 1;
    let path = format!(
        "{}/rows[{ROW}]/row/leaf_racks[{k}]/rack",
        b.cfg.hall_path(HALL)
    );
    let lost = scope(graph_b(), b, &path);
    let want = expect(
        b,
        |l| (l.hall, l.row) == (HALL, ROW) && l.leaf_rack == k,
        |l| (l.hall, l.row) == (HALL, ROW) && l.plane / 8 == k,
    );
    // Faces 2k and 2k+1 (two NICs' worth: one NIC, both breakouts): 8 lanes of each node.
    assert_eq!(want.0.len(), b.cfg.racks * NODES * 8);
    assert_eq!(want.1.len(), 8 * b.cfg.d() * 4);
    assert_lost(&lost, want, "leaf rack");
    assert!(per_node(&lost).values().all(|n| *n == 8));
}

#[test]
fn one_row_end_part_fails_four_uplink_lanes_on_each_leaf_of_the_pair() {
    let b = built_b();
    let (pair, plane, t) = (HALL % b.cfg.hp(), 13, 4);
    let path = format!("{}/part", b.cfg.eor_part_path(HALL, pair, plane, t));
    let lost = scope(graph_b(), b, &path);
    let want = expect(b, none_node, |l| {
        (l.hall, l.row / 2, l.plane, l.face) == (HALL, pair, plane, t)
    });
    // In face 0 from row 2q, in face 1 from row 2q+1: 4 lanes each.
    assert_eq!(want.1.len(), 8);
    assert_lost(&lost, want, "row-end part");
    assert_eq!(
        per_leaf_up(&lost),
        BTreeMap::from([
            ((HALL, 2 * pair, plane), 4),
            ((HALL, 2 * pair + 1, plane), 4)
        ])
    );
}

#[test]
fn one_row_end_tray_fails_its_parts_by_the_planes_they_serve() {
    let b = built_b();
    let (pair, e) = (0, 3);
    let (d, pl) = (b.cfg.d(), b.cfg.pl());
    let parts = pl * d;
    for x in 0..b.cfg.trays_per_eor_rack() {
        let path = format!(
            "{}/pairs[{pair}]/racks[{e}]/rack/trays[{x}]/tray",
            b.cfg.hall_path(HALL)
        );
        let lost = scope(graph_b(), b, &path);
        let populated = (parts - 8 * x).min(8);
        let idxs: BTreeSet<usize> = (8 * x..8 * x + populated).collect();
        let want = expect(b, none_node, |l| {
            (l.hall, l.row / 2) == (HALL, pair)
                && l.plane / pl == e
                && idxs.contains(&((l.plane % pl) * d + l.face))
        });
        assert_eq!(want.1.len(), populated * 8, "tray {x}");
        assert_lost(&lost, want, &format!("tray {x}"));
    }
    // A tray takes whole parts of at most 8 positions: PL D / 8 trays hold every part.
    assert_eq!(b.cfg.trays_per_eor_rack(), d);
}

#[test]
fn one_row_end_rack_takes_its_planes_from_both_leaves_of_the_pair() {
    let b = built_b();
    let (pair, e) = (0, 2);
    let path = format!("{}/pairs[{pair}]/racks[{e}]/rack", b.cfg.hall_path(HALL));
    let lost = scope(graph_b(), b, &path);
    let pl = b.cfg.pl();
    let want = expect(b, none_node, |l| {
        (l.hall, l.row / 2) == (HALL, pair) && l.plane / pl == e
    });
    // PL planes by D up faces by 2 rows by 4 lanes.
    assert_eq!(want.1.len(), pl * b.cfg.d() * 2 * 4);
    assert_lost(&lost, want, "row-end rack");
    // Each of the 2 PL leaves of the pair in those planes loses all D faces: D x 4 lanes.
    assert_eq!(per_leaf_up(&lost).len(), 2 * pl);
    assert!(per_leaf_up(&lost).values().all(|n| *n == b.cfg.d() * 4));
}

#[test]
fn a_row_end_trunk_fails_two_lanes_from_each_leaf_of_the_pair() {
    let b = built_b();
    let (pair, plane, t, o) = (0, 22, 7, 1);
    let trunk = 2 * t + o;
    let path = format!(
        "{}/trunks[{o}]/trunk",
        b.cfg.eor_part_path(HALL, pair, plane, t)
    );
    let lost = scope(graph_b(), b, &path);
    let want = expect(b, none_node, |l| l.cables.contains(&path));
    // Out face o carries 2 lanes of each of the pair's two leaves.
    assert_eq!(want.1.len(), 4);
    assert_lost(&lost, want, "row-end trunk");
    assert_eq!(
        per_leaf_up(&lost),
        BTreeMap::from([
            ((HALL, 2 * pair, plane), 2),
            ((HALL, 2 * pair + 1, plane), 2)
        ])
    );
    // It goes to spine hall T mod SPINE_HALLS, class T div SPINE_HALLS.
    assert!(lost
        .up
        .iter()
        .all(|l| l.spine_hall == trunk % b.cfg.spine_halls));
}

#[test]
fn a_frame_patch_cable_fails_the_lanes_of_its_trunk() {
    let b = built_b();
    let (h, s, w) = (1, 37, 2);
    let path = format!("{}/faces[{w}]/patch", b.cfg.spine_rack_path(h, s));
    let lost = scope(graph_b(), b, &path);
    let want = expect(b, none_node, |l| l.cables.contains(&path));
    assert_eq!(want.1.len(), 4);
    assert_lost(&lost, want, "frame patch cable");
    assert!(lost
        .up
        .iter()
        .all(|l| l.spine_hall == h && l.spine == s && l.spine_face == w));
}

#[test]
fn one_spine_equals_its_frame_and_loses_its_faces_from_the_two_cells_it_joins() {
    let b = built_b();
    let cfg = &b.cfg;
    // Hall 1, plane 5, class 2, spine 1 of the class (k = 1): spine index (P CH + c) M + k.
    let (h, plane, class, k) = (1, 5, 2, 1);
    let s = (plane * cfg.ch(h) + class) * cfg.m() + k;
    let spine = cfg.spine_rack_path(h, s);
    let want = expect(b, none_node, |l| (l.spine_hall, l.spine) == (h, s));
    // One whole trunk per face: 4 lanes (2 from each leaf of a pair), 4 faces.
    assert_eq!(want.1.len(), cfg.faces() * 4);
    for unit in ["spine", "frame"] {
        let lost = scope(graph_b(), b, &format!("{spine}/{unit}"));
        assert_lost(
            &lost,
            expect(b, none_node, |l| (l.spine_hall, l.spine) == (h, s)),
            unit,
        );
        assert!(lost.node.is_empty());
        // The two cells of the spine, by the round robin: rnd = c mod (C - 1), k = 1: cells
        // (rnd - 1) mod 3 and (rnd + 1) mod 3 of C = 4.
        let cells: BTreeSet<usize> = lost
            .up
            .iter()
            .map(|l| up_map(cfg, l.hall, l.row, l.plane, l.face, l.lane).pair / cfg.cell())
            .collect();
        let rnd = class % (cfg.cells() - 1);
        let want_cells = BTreeSet::from([
            (rnd + cfg.cells() - 1 - k) % (cfg.cells() - 1),
            (rnd + k) % (cfg.cells() - 1),
        ]);
        assert_eq!(cells, want_cells, "{unit}");
        assert_eq!(cells.len(), 2);
        // Faces 0..CELL hold one cell's pairs and CELL..2 CELL the other's, each once.
        let faces: BTreeSet<usize> = lost.up.iter().map(|l| l.spine_face).collect();
        assert_eq!(faces, (0..cfg.faces()).collect::<BTreeSet<_>>());
    }
}

#[test]
fn a_spine_rack_takes_its_spines_and_a_spine_hall_costs_each_leaf_by_formula() {
    let b = built_b();
    let cfg = &b.cfg;
    let (h, x) = (0, 3);
    let lost = scope(
        graph_b(),
        b,
        &format!("{}/racks[{x}]/rack", cfg.spine_hall_path(h)),
    );
    assert_lost(
        &lost,
        expect(b, none_node, |l| {
            l.spine_hall == h && l.spine / cfg.spr() == x
        }),
        "spine rack",
    );
    // SPR spines of FACES faces of 4 lanes.
    assert_eq!(lost.up.len(), cfg.spr() * cfg.faces() * 4);
    for h in 0..cfg.spine_halls {
        let lost = scope(graph_b(), b, &cfg.spine_hall_path(h));
        assert_lost(
            &lost,
            expect(b, none_node, |l| l.spine_hall == h),
            &format!("spine hall {h}"),
        );
        // A leaf sends 2 lanes to each class's trunk of its pair: 2 CH(h) lanes to hall h.
        let leaves = per_leaf_up(&lost);
        assert_eq!(leaves.len(), cfg.leaves());
        assert!(
            leaves.values().all(|n| *n == 2 * cfg.ch(h)),
            "hall {h}: {:?}",
            leaves.values().collect::<BTreeSet<_>>()
        );
        // Over the whole leaf: the halls partition its 4 D lanes.
        assert_eq!(lost.up.len(), cfg.leaves() * 2 * cfg.ch(h));
    }
    let total: usize = (0..cfg.spine_halls).map(|h| 2 * cfg.ch(h)).sum();
    assert_eq!(total, cfg.d() * 4);
}

#[test]
fn on_a_plane_that_fits_one_spine_a_spine_is_a_class_and_a_hall_takes_its_classes() {
    let b = built_a();
    let cfg = &b.cfg;
    assert!(!cfg.multi());
    let g = graph_a();
    // Hall 1, plane 3, class 4: the one spine of the class, with both row pairs' trunks.
    let (h, plane, class) = (1, 3, 4);
    let s = plane * cfg.ch(h) + class;
    let lost = scope(g, b, &format!("{}/spine", cfg.spine_rack_path(h, s)));
    assert_lost(
        &lost,
        expect(b, none_node, |l| (l.spine_hall, l.spine) == (h, s)),
        "spine",
    );
    assert_eq!(lost.up.len(), cfg.pairs() * 4);
    // The frame is a 2-position frame: both its positions are in use.
    assert_eq!(cfg.frame_size(), 2);
    assert_eq!(cfg.faces(), cfg.pairs());
    for h in 0..cfg.spine_halls {
        let lost = scope(g, b, &cfg.spine_hall_path(h));
        assert_eq!(lost.up.len(), cfg.leaves() * 2 * cfg.ch(h));
        assert!(per_leaf_up(&lost).values().all(|n| *n == 2 * cfg.ch(h)));
    }
}

// ---- Whole-fabric materialize ----

#[test]
fn whole_fabric_materialize_places_every_tray_and_every_rack_budget_by_formula() {
    let b = built_a();
    let cfg = &b.cfg;
    let view = fabric_engine::materialization::materialize(
        &b.compiled.fabric,
        fabric_model::MaterializeDefaults::default(),
    )
    .unwrap();
    let reloaded: fabric_model::materialized::MaterializedView =
        serde_json::from_value(serde_json::to_value(&view).unwrap()).unwrap();
    fabric_model::materialized::validate_materialized_identities(&reloaded).unwrap();
    fabric_model::materialized::validate_materialized_rack_placements(&reloaded).unwrap();
    let place = &view.device_rack_placements;
    let trays: BTreeMap<_, _> = view
        .rack_equipment
        .iter()
        .filter(|item| item.role == fabric_model::RackEquipmentRole::ModuleTray)
        .map(|item| (item.path.as_str(), item))
        .collect();
    let pairs_of_node_racks = cfg.racks / 2;
    // Panel trays: per row 4 leaf racks x 2 groups x PAIRS panels; row-end trays: per pair ER racks
    // of D trays.
    let panels = cfg.halls * cfg.rows * 8 * pairs_of_node_racks;
    let eor = cfg.halls * cfg.hp() * cfg.er() * cfg.trays_per_eor_rack();
    assert_eq!(trays.len(), panels + eor);
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            for f in 0..8 {
                for j in 0..pairs_of_node_racks {
                    let path = format!("{}/panels[{j}]/tray", cfg.group_path(hall, row, f));
                    let tray = trays[path.as_str()];
                    assert_eq!(
                        (tray.height_u, tray.module_positions),
                        (2, Some(9)),
                        "{path}"
                    );
                    // A group stands from U 1 + g (2 PAIRS + 8): its panels at 2 each.
                    let start = 1 + (f % 2) * (2 * pairs_of_node_racks + 8) + 2 * j;
                    assert_eq!(place[&path].start_u as usize, start, "{path}");
                    let modules = view
                        .panels
                        .iter()
                        .filter(|p| p.tray.as_ref().is_some_and(|t| t.tray_id == path))
                        .count();
                    assert_eq!(modules, MODULES, "{path}");
                }
            }
        }
        for q in 0..cfg.hp() {
            for e in 0..cfg.er() {
                for x in 0..cfg.trays_per_eor_rack() {
                    let path = format!(
                        "{}/pairs[{q}]/racks[{e}]/rack/trays[{x}]/tray",
                        cfg.hall_path(hall)
                    );
                    let tray = trays[path.as_str()];
                    assert_eq!(
                        (tray.height_u, tray.module_positions),
                        (1, Some(8)),
                        "{path}"
                    );
                    assert_eq!(place[&path].start_u as usize, 1 + x, "{path}");
                }
            }
        }
    }
    // The rack budgets: units placed in each rack, against the formula of its kind.
    let mut used: BTreeMap<&str, u32> = BTreeMap::new();
    for p in place.values() {
        *used.entry(p.rack_path.as_str()).or_default() += p.height_u;
    }
    let mut counts = BTreeMap::<&str, usize>::new();
    for (rack, units) in &used {
        let (kind, want) = if rack.contains("/node_racks[") {
            // 18 computers and 9 switch trays of 1U.
            ("node", 18 + 9)
        } else if rack.contains("/leaf_racks[") {
            // Two groups: PAIRS panels (2U) and 4 leaves (2U) each.
            ("leaf", 2 * (2 * pairs_of_node_racks + 8))
        } else if rack.contains("/pairs[") {
            // D trays of 1U.
            ("eor", cfg.trays_per_eor_rack())
        } else {
            assert!(rack.contains("/spine_halls["), "{rack}");
            let h = num(rack, "spine_halls[");
            let x = num(rack, "racks[");
            let spines = cfg.spines_in_hall(h);
            let here = (spines - x * cfg.spr()).min(cfg.spr());
            ("spine", here * (2 + cfg.frame_units()))
        };
        assert_eq!(*units as usize, want, "{rack}");
        assert!(*units as usize <= RACK_UNITS, "{rack}");
        *counts.entry(kind).or_default() += 1;
    }
    assert_eq!(
        counts,
        BTreeMap::from([
            ("node", cfg.halls * cfg.rows * cfg.racks),
            ("leaf", cfg.halls * cfg.rows * 4),
            ("eor", cfg.halls * cfg.hp() * cfg.er()),
            (
                "spine",
                (0..cfg.spine_halls)
                    .map(|h| cfg.spine_racks_in_hall(h))
                    .sum()
            ),
        ])
    );
    // Starts: computers U 1+c, switch trays U 19+s; leaf and panel positions in a group; a spine
    // rack stacks a frame of FU units and the 2U spine above it per spine.
    let rack = cfg.node_rack_path(1, 0, 1);
    for c in 0..18 {
        let p = &place[&format!("{rack}/computers[{c}]/unit")];
        assert_eq!((p.start_u as usize, p.height_u), (1 + c, 1));
    }
    for s in 0..9 {
        let p = &place[&format!("{rack}/switches[{s}]/unit")];
        assert_eq!((p.start_u as usize, p.height_u), (19 + s, 1));
    }
    for (g, o) in [(0usize, 0usize), (1, 3)] {
        let group = format!("{}/leaves[{o}]/leaf", cfg.group_path(0, 1, 4 + g));
        let p = &place[&group];
        let base = 1 + g * (2 * pairs_of_node_racks + 8);
        assert_eq!(
            (p.start_u as usize, p.height_u),
            (base + 2 * pairs_of_node_racks + 2 * o, 2)
        );
    }
    let (fu, spr) = (cfg.frame_units(), cfg.spr());
    for h in 0..cfg.spine_halls {
        for s in [0, spr - 1, spr, cfg.spines_in_hall(h) - 1] {
            let path = cfg.spine_rack_path(h, s);
            let slot = s % spr;
            let frame = &place[&format!("{path}/frame")];
            let spine = &place[&format!("{path}/spine")];
            assert_eq!(
                (frame.start_u as usize, frame.height_u as usize),
                (1 + (2 + fu) * slot, fu)
            );
            assert_eq!(
                (spine.start_u as usize, spine.height_u),
                (1 + (2 + fu) * slot + fu, 2)
            );
        }
    }
    // Every module is in a tray: a panel has a height of its own only as a frame.
    for panel in &view.panels {
        if panel.id.ends_with("/frame") {
            assert!(
                panel.height_u == Some(fu as u32) && panel.tray.is_none(),
                "{}",
                panel.id
            );
        } else {
            assert!(
                panel.height_u.is_none() && panel.tray.is_some(),
                "{}",
                panel.id
            );
        }
    }
}

#[test]
fn the_36_connector_panel_is_a_full_nine_module_tray_at_every_admitted_racks_per_row() {
    // 36 rear positions of two 18-node racks, 9 modules of 4 in one 2U tray, whatever RACKS is.
    for racks in [2usize, 4] {
        let b = if racks == 2 { built_m2() } else { &build(m(4)) };
        let cfg = &b.cfg;
        assert_eq!(cfg.d(), 9 * racks / 2);
        let view = fabric_engine::materialization::materialize(
            &b.compiled.fabric,
            fabric_model::MaterializeDefaults::default(),
        )
        .unwrap();
        let tray = view
            .rack_equipment
            .iter()
            .find(|i| i.path.ends_with("groups[0]/group/panels[0]/tray"))
            .unwrap();
        assert_eq!((tray.height_u, tray.module_positions), (2, Some(9)));
        let modules = view
            .panels
            .iter()
            .filter(|p| p.tray.as_ref().is_some_and(|t| t.tray_id == tray.path))
            .count();
        assert_eq!(modules, 9);
        // The leaf rack: PAIRS = racks / 2 panels per group: 2 (2 PAIRS + 8) of 48 units.
        let used: u32 = view
            .device_rack_placements
            .iter()
            .filter(|(path, _)| path.contains("/rows[0]/row/leaf_racks[0]/rack/"))
            .map(|(_, p)| p.height_u)
            .sum();
        assert_eq!(used as usize, 2 * (racks + 8));
    }
}

// ---- Port templates: optics per leaf ----

fn optics_by_device<'a>(
    fabric: &'a fabric_model::FabricDef,
    suffix: &str,
) -> BTreeMap<&'a str, Vec<&'a fabric_model::TransceiverDef>> {
    let mut result: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for optic in &fabric.transceivers {
        let (device, _) = optic.id.rsplit_once('/').unwrap();
        if device.ends_with(suffix) {
            result.entry(device).or_default().push(optic);
        }
    }
    result
}

fn check_optics(b: &StagedUnits) {
    let cfg = &b.cfg;
    let d = cfg.d();
    let leaves = optics_by_device(&b.compiled.fabric, "/leaf");
    assert_eq!(leaves.len(), cfg.leaves());
    for (leaf, optics) in &leaves {
        // D down + D up faces, two to a cage: D optics, none spare.
        assert_eq!(optics.len(), d, "{leaf}");
        if d % 2 == 1 {
            // The cage (D - 1) / 2 holds the last down face and the first up face.
            let mixed = optics
                .iter()
                .find(|o| o.id == format!("{leaf}/xcvr{}", (d - 1) / 2))
                .unwrap();
            assert_eq!(
                mixed.connector_ids,
                [format!("{leaf}/d{}_0", d - 1), format!("{leaf}/u0_0")]
            );
        }
    }
    // A computer has one optic per NIC, 4.
    let nodes = optics_by_device(&b.compiled.fabric, "/unit");
    let computers: Vec<_> = nodes
        .iter()
        .filter(|(p, _)| p.contains("/computers["))
        .collect();
    assert_eq!(computers.len(), cfg.nodes());
    assert!(computers.iter().all(|(_, o)| o.len() == 4));
    // A spine has ceil(faces / 2) optics.
    let spines = optics_by_device(&b.compiled.fabric, "/spine");
    assert_eq!(spines.len(), cfg.spines());
    assert!(spines.values().all(|o| o.len() == cfg.ports()));
}

#[test]
fn a_leaf_has_d_optics_and_the_odd_face_shares_a_cage_at_two_four_and_six_racks() {
    // D = 9 (odd, mixed cage 4), 18 (even), 27 (odd, mixed cage 13).
    check_optics(built_m2());
    check_optics(&build(m(4)));
    check_optics(&build(m(6)));
}

#[test]
fn the_leaf_and_spine_templates_expand_to_the_full_dimensions() {
    use fabric_design::specification::{
        HdlPort, ParameterValue, PortDirection, SpecificationRegistry,
    };
    let text = fs::read_to_string(fixture().join("specifications.json")).unwrap();
    let registry = SpecificationRegistry::from_json(&text)
        .map_err(|e| e.0)
        .unwrap();
    let port = |width| HdlPort {
        direction: PortDirection::Inout,
        width,
    };
    let int = |pairs: &[(&str, i64)]| -> BTreeMap<String, ParameterValue> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), ParameterValue::Integer(*v)))
            .collect()
    };
    // The leaf at RACKS = 10: D = 45 down and 45 up faces, 45 cages and optics, 8 D terminals.
    let d = FULL.d();
    assert_eq!(d, 45);
    let leaf = registry
        .bind(
            "hyperscale.leaf.v1",
            &BTreeMap::from([
                ("down".to_owned(), port(4 * d)),
                ("up".to_owned(), port(4 * d)),
            ]),
            &int(&[("DOWN_FACES", d as i64), ("UP_FACES", d as i64)]),
        )
        .map_err(|e| e.0)
        .unwrap();
    let spec = &leaf.specification;
    assert_eq!(spec.transceivers.len(), d);
    assert_eq!(spec.terminals.len(), 8 * d);
    assert_eq!(spec.port_capacity_partitions.len(), d);
    // 64 cages of the switch hold 2 x 45 of 128 faces (the unused cages are not modelled).
    assert!(spec.transceivers.len() <= 64);
    // The spine at 64 cages (128 faces): 64 optics, 512 terminals.
    let spine = registry
        .bind(
            "hyperscale.spine.v1",
            &BTreeMap::from([("p".to_owned(), port(8 * 64))]),
            &int(&[("PORTS", 64)]),
        )
        .map_err(|e| e.0)
        .unwrap();
    assert_eq!(spine.specification.transceivers.len(), 64);
    assert_eq!(spine.specification.terminals.len(), 8 * 64);
    // A full node: 4 cages of two faces.
    assert_eq!(
        registry
            .bind(
                "hyperscale.computer.v1",
                &BTreeMap::from([
                    ("nic".to_owned(), port(32)),
                    ("nvlink".to_owned(), port(72))
                ]),
                &BTreeMap::new(),
            )
            .map_err(|e| e.0)
            .unwrap()
            .specification
            .transceivers
            .len(),
        4
    );
}

// ---- Optical, fiber, polarity, latency, spread ----

fn leaf_class(budgets: &OpticalBudgets) -> Vec<&fabric_model::optical::OpticalClass> {
    budgets
        .classes
        .iter()
        .filter(|c| c.from.specification == "hyperscale.leaf.v1")
        .collect()
}

fn node_class(budgets: &OpticalBudgets) -> Vec<&fabric_model::optical::OpticalClass> {
    budgets
        .classes
        .iter()
        .filter(|c| c.from.specification.starts_with("hyperscale.computer"))
        .collect()
}

#[test]
fn every_link_is_within_budget_matched_and_correct_with_the_loss_by_formula() {
    let b = built_a();
    let budgets = &b.compiled.optical_budgets;
    assert_eq!(budgets.constraints, ConstraintMode::Strict);
    let node = node_class(budgets);
    let up = leaf_class(budgets);
    assert_eq!(
        node.iter().map(|c| c.links).sum::<u64>(),
        b.cfg.node_lanes() as u64
    );
    assert_eq!(
        up.iter().map(|c| c.links).sum::<u64>(),
        b.cfg.uplink_lanes() as u64
    );
    assert_eq!(b.cfg.node_lanes(), b.cfg.uplink_lanes());
    for class in node.iter().chain(up.iter()) {
        assert_eq!(class.state, LinkState::WithinBudget, "{class:#?}");
        assert_eq!(class.fiber, FiberState::Matched);
        assert_eq!(class.worst_grade, Some(FiberGrade::Os2));
        assert_eq!(class.polarity, PolarityState::Correct);
        assert!(class.unstated.is_empty(), "{:?}", class.unstated);
    }
    assert_eq!(budgets.findings().count(), 0);
    // Mated pair 350 mdB, fiber 0.4 dB/km rounded up per cable (400 mdB per km: 15 m is 6 mdB, 1.5 m
    // is 1, 175 m is 70). Node to leaf: trunk connector 15 m, the 4 x 4 part (2 mated pairs), patch
    // 1.5 m: 16.5 m. Leaf to spine: patch 15 m, the two-face part (2 pairs), trunk 175 m, the frame
    // (1 pair), patch 15 m: 205 m. Budget 3,000 mdB and reach 500 m on every optic.
    let pair = 350u64;
    let fiber = |mm: u64| (mm * 400).div_ceil(1_000_000);
    let node_loss = 2 * pair + fiber(NODE_TRUNK_MM) + fiber(PANEL_PATCH_MM);
    let up_loss = 3 * pair + fiber(EOR_PATCH_MM) + fiber(TRUNK_MM) + fiber(FRAME_PATCH_MM);
    assert_eq!((node_loss, up_loss), (707, 1132));
    for class in &node {
        assert_eq!(
            class.length_nm,
            (NODE_TRUNK_MM + PANEL_PATCH_MM) * 1_000_000
        );
        assert_eq!(class.loss_mdb, node_loss);
        assert_eq!(class.margin_mdb, Some(3000 - node_loss as i64));
        assert_eq!(
            class.reach_margin_nm,
            Some(500_000_000_000 - class.length_nm as i64)
        );
    }
    for class in &up {
        assert_eq!(
            class.length_nm,
            (EOR_PATCH_MM + TRUNK_MM + FRAME_PATCH_MM) * 1_000_000
        );
        assert_eq!(class.length_nm, 205_000_000_000);
        assert_eq!(class.loss_mdb, up_loss);
        assert_eq!(class.margin_mdb, Some(3000 - up_loss as i64));
        // 295 m of reach margin.
        assert_eq!(class.reach_margin_nm, Some(295_000_000_000));
    }
}

#[test]
fn the_manufactured_cable_types_are_mpo12_four_lane_type_a_and_the_profile_is_untouched() {
    // Every cable is a 4-lane MPO12 of manufactured type A (straight), the only type the built-in
    // profile keeps lane for lane; each lane link crosses exactly one crossing part (the 4 x 4
    // module or the two-face part), so transmit meets receive. The MPO-12 follow-up of RT-ARCH-817
    // (a real DR4 layout may want Type B, unsourced) is open and no profile is changed.
    let spec: Value =
        serde_json::from_str(&fs::read_to_string(fixture().join("specifications.json")).unwrap())
            .unwrap();
    let cables: Vec<_> = spec["components"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "cable")
        .collect();
    assert_eq!(cables.len(), 1);
    assert_eq!(cables[0]["id"], "hyperscale.lane_cable.v1");
    assert_eq!(cables[0]["cable"]["polarity"], "type_a");
    // The connector of each end is its terminal's (RT-ARCH-974).
    assert!(cables[0]["cable"].get("connector").is_none());
    assert!(cables[0]["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .all(|terminal| terminal["connector"] == "Mpo12"));
    assert_eq!(
        cables[0]["cable"]["fiber"],
        json!({"type": "single_mode", "grade": "os2"})
    );
    let mpo = &spec["connectors"][0];
    assert_eq!(mpo["id"], "Mpo12");
    assert_eq!(mpo["positions"], 12);
    assert_eq!(mpo["mated_pair_loss"]["millidecibels"], 350);
    let pairs: Vec<_> = mpo["active_pairs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["tx_position"].as_u64().unwrap(),
                p["rx_position"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(pairs, [(0, 8), (1, 9), (2, 10), (3, 11)]);
    for part in ["hyperscale.shuffle4.v1", "hyperscale.shuffle2.v1"] {
        let c = spec["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == part)
            .unwrap();
        assert_eq!(c["panel"]["fiber_map"], "crossed", "{part}");
    }
}

#[test]
fn removing_one_fact_makes_exactly_the_affected_links_unknown() {
    let edit = |part: &'static str, f: fn(&mut Value)| {
        move |spec: &mut Value| {
            for c in spec["components"].as_array_mut().unwrap() {
                if c["id"] == part {
                    f(c);
                }
            }
        }
    };
    // The two-face part's fiber map: only the leaf to spine links.
    let compiled = strict(
        m(2),
        plain,
        edit("hyperscale.shuffle2.v1", |c| {
            c["panel"].as_object_mut().unwrap().remove("fiber_map");
        }),
    );
    let budgets = &compiled.optical_budgets;
    assert!(leaf_class(budgets)
        .iter()
        .all(|c| c.polarity == PolarityState::Unknown));
    assert!(node_class(budgets)
        .iter()
        .all(|c| c.polarity == PolarityState::Correct));
    // The 4 x 4 part's fiber: only the node to leaf links.
    let compiled = strict(
        m(2),
        plain,
        edit("hyperscale.shuffle4.v1", |c| {
            c["panel"].as_object_mut().unwrap().remove("fiber");
        }),
    );
    let budgets = &compiled.optical_budgets;
    assert!(node_class(budgets)
        .iter()
        .all(|c| c.fiber == FiberState::Unknown));
    assert!(leaf_class(budgets)
        .iter()
        .all(|c| c.fiber == FiberState::Matched));
    // The node optic's reach: its links are unknown, never passing.
    let dir = stage(
        m(2),
        plain,
        edit("hyperscale.computer.v1", |c| {
            for mode in c["modes"].as_array_mut().unwrap() {
                if mode["id"] == "eth100" {
                    mode.as_object_mut().unwrap().remove("reach");
                }
            }
        }),
    );
    let compiled = compile_in(&dir, ConstraintMode::Warn).unwrap();
    let budgets = &compiled.optical_budgets;
    assert!(node_class(budgets)
        .iter()
        .all(|c| c.state == LinkState::Unknown));
    assert!(leaf_class(budgets)
        .iter()
        .all(|c| c.state == LinkState::WithinBudget));
    // The frame's internal loss: only the leaf to spine links gain it.
    let compiled = strict(
        m(2),
        plain,
        edit("hyperscale.frame2.v1", |c| {
            c["panel"]["internal_loss"]["value"]["literal"] = json!(100);
        }),
    );
    let budgets = &compiled.optical_budgets;
    assert!(leaf_class(budgets)
        .iter()
        .all(|c| c.loss_mdb == 3 * 350 + 82 + 100));
    assert!(node_class(budgets)
        .iter()
        .all(|c| c.loss_mdb == 2 * 350 + 7));
}

#[test]
fn a_multimode_cord_is_a_fiber_mismatch() {
    let dir = stage(m(2), plain, |spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "hyperscale.lane_cable.v1" {
                c["cable"]["fiber"] = json!({"type": "multimode", "grade": "om4"});
            }
        }
    });
    let error = error_of(&dir);
    assert!(
        error.to_lowercase().contains("fiber") || error.contains("multimode"),
        "{error}"
    );
}

#[test]
fn the_worst_latency_equals_the_formula_and_the_path_spread_is_zero_within_a_zero_bound() {
    let b = built_a();
    let bounds = &b.compiled.latency_bounds;
    assert_eq!(bounds.domains.len(), PLANES);
    // 5 ns per meter, 7 microseconds per switch, 0 inside the parts. Furthest nodes of a plane:
    // NIC, 16.5 m, leaf, 205 m, spine, 205 m, leaf, 16.5 m, NIC: three switches and
    // 2 (16.5 + 205) m of cable.
    let cable_mm = 2 * (NODE_TRUNK_MM + PANEL_PATCH_MM + EOR_PATCH_MM + TRUNK_MM + FRAME_PATCH_MM);
    let want: u64 = 3 * 7_000_000 + cable_mm * 5_000 / 1_000;
    assert_eq!(want, 23_215_000);
    for domain in &bounds.domains {
        assert!(domain.exact, "{}", domain.domain);
        assert_eq!(domain.worst_ps, want, "{}", domain.domain);
        assert_eq!(domain.max_ps, 30_000_000);
        assert_eq!(domain.state, LatencyState::WithinBound);
        // Every minimum-hop path of a pair crosses the same cables and parts: a zero spread.
        let spread = domain.path_spread.as_ref().expect("a path spread");
        assert_eq!(spread.state, LatencyState::WithinBound, "{}", domain.domain);
        assert_eq!(spread.max_ps, Some(0));
        assert_eq!((spread.worst_half_ps, spread.worst_ps), (0, 0));
        assert_eq!(spread.margin_ps, Some(0));
        assert!(spread.differs.is_empty() && spread.unstated.is_empty());
    }
}

#[test]
fn removing_a_latency_fact_makes_the_domains_unknown_and_a_tight_hop_bound_is_refused() {
    let dir = stage(A, plain, |spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "hyperscale.shuffle2.v1" {
                c["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("internal_latency");
            }
        }
    });
    let compiled = compile_in(&dir, ConstraintMode::Warn).unwrap();
    assert!(compiled.latency_bounds.domains.iter().all(|d| !d.exact));
    // Leaf, spine, leaf: NIC, leaf, spine, leaf, NIC is four lane links and three forwarding
    // devices of two internal hops each, 10 graph edges; 9 is refused.
    let dir = stage(
        A,
        |name, t| {
            if name == "constraints.tcl" {
                t.replace("RT_MAX_HOP_COUNT 10", "RT_MAX_HOP_COUNT 9")
            } else {
                t
            }
        },
        |_| {},
    );
    let error = error_of(&dir);
    assert!(
        error.contains("is 10 graph-edge hops, exceeding 9"),
        "{error}"
    );
}

// ---- Mutations ----

/// The constraints without the plane domains and their bounds (every `for P` loop), which a
/// rewired design would violate by design.
fn without_domains(mut text: String) -> String {
    let marker = "for {set P 0} {$P<32} {incr P} {";
    while let Some(at) = text.find(marker) {
        let mut depth = 1usize;
        let mut end = text.len();
        for (i, ch) in text[at + marker.len()..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = at + marker.len() + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        text.replace_range(at..end, "");
    }
    text
}

fn no_domains(name: &str, t: String) -> String {
    if name == "constraints.tcl" {
        without_domains(t)
    } else {
        t
    }
}

const CABLE: &str =
    "hs_lane_cable #(.LENGTH_MM(LENGTH_MM)) cable(.a(near[n*4+:4]),.b(far[n*4+:4]));";

#[test]
fn a_changed_4x4_map_moves_the_lanes_and_a_non_bijective_two_face_map_is_refused() {
    let identity = |spec: &mut Value| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "hyperscale.shuffle4.v1" {
                c["panel"]["wiring"]["mapping"] = json!((0..16).collect::<Vec<_>>());
            }
        }
    };
    // With the plane domains in force the build is refused: a leaf is no longer one plane.
    let dir = stage(m(2), plain, identity);
    assert!(
        error_of(&dir).contains("unreachable"),
        "the plane domains refuse it"
    );
    // Without them the lanes move: no lane changes plane, so the closed form fails.
    let b = strict(m(2), no_domains, identity);
    assert_ne!(node_lanes(&m(2), &b.fabric), expected_node_lanes(&m(2)));
    // The unchanged design equals its closed form.
    let b = built_m2();
    assert_eq!(node_lanes(&b.cfg, &b.compiled.fabric), b.expected_node);
    // A non-bijective two-face map is refused.
    let bad = stage(m(2), plain, |spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "hyperscale.shuffle2.v1" {
                c["panel"]["wiring"]["mapping"] = json!([0, 4, 1, 5, 6, 2, 7, 7]);
            }
        }
    });
    assert!(compile_in(&bad, ConstraintMode::Strict).is_err());
}

#[test]
fn two_node_cables_swapped_in_every_trunk_move_exactly_the_lanes_of_those_two_nodes() {
    let swapped = |name: &str, t: String| {
        if name == "design.v" {
            assert!(t.contains(CABLE));
            t.replace(
                CABLE,
                "hs_lane_cable #(.LENGTH_MM(LENGTH_MM)) cable(.a(near[n*4+:4]),.b(far[(n==0 ? 1 : n==1 ? 0 : n)*4+:4]));",
            )
        } else {
            t
        }
    };
    // Nodes 0 and 1 of every rack trade rear positions: their lanes land on each other's shuffle
    // in faces, so the plane domains refuse the build.
    let dir = stage(m(2), swapped, |_| {});
    assert!(
        error_of(&dir).contains("unreachable"),
        "the plane domain refuses it"
    );
    let dir = stage(m(2), |name, t| no_domains(name, swapped(name, t)), |_| {});
    let compiled = compile_in(&dir, ConstraintMode::Strict).unwrap();
    let cfg = m(2);
    let found = node_lanes(&cfg, &compiled.fabric);
    let want = expected_node_lanes(&cfg);
    let wanted: BTreeSet<_> = want.iter().collect();
    let changed: Vec<_> = found.iter().filter(|l| !wanted.contains(l)).collect();
    // Both rows, both racks, nodes 0 and 1, all 8 faces by 4 lanes.
    assert!(changed.iter().all(|l| l.node < 2));
    assert_eq!(changed.len(), cfg.rows * cfg.racks * 2 * 8 * 4);
    assert_eq!(found.len(), want.len());
}

// ---- The full design by formula ----

#[test]
fn the_totals_of_the_full_design_equal_the_plans_formulas() {
    let c = FULL;
    assert_eq!((c.halls, c.floors, c.spine_halls), (192, 12, 4));
    let rows = c.halls * c.rows;
    let pairs = c.pairs();
    let node_racks = rows * c.racks;
    let leaves = c.leaves();
    let leaf_racks = rows * 4;
    let panels = leaf_racks * 2 * (c.racks / 2);
    let eor_parts = pairs * PLANES * c.d();
    let eor_trays = eor_parts / 8;
    let eor_racks = pairs * c.er();
    let spine_trunks = pairs * PLANES * c.tr();
    assert_eq!(rows, 1_536);
    assert_eq!(pairs, 768);
    assert_eq!(c.d(), 45);
    assert_eq!(c.tr(), 90);
    assert_eq!(c.nodes(), 276_480);
    assert_eq!(node_racks, 15_360);
    // 8 trunks per node rack, each of 18 four-lane cables.
    assert_eq!(node_racks * 8, 122_880);
    assert_eq!(node_racks * 8 * NODES, 2_211_840);
    assert_eq!(leaves, 49_152);
    assert_eq!(leaf_racks, 6_144);
    // 2 groups per leaf rack, 5 panels per group; 9 shuffle modules per panel, 4 patch cables each.
    assert_eq!(panels, 61_440);
    assert_eq!(panels * MODULES, 552_960);
    assert_eq!(panels * MODULES * 4, 2_211_840);
    assert_eq!(eor_parts, 1_105_920);
    assert_eq!(eor_parts / pairs, 1_440);
    assert_eq!(eor_trays, 138_240);
    assert_eq!(eor_trays / pairs, 180);
    assert_eq!(eor_racks, 3_072);
    assert_eq!(c.trays_per_eor_rack(), 45);
    // A trunk is one spine face; every trunk one frame position and one patch cable.
    assert_eq!(spine_trunks, 2_211_840);
    assert_eq!(c.spines(), 17_280);
    assert_eq!(
        (0..4).map(|h| c.spines_per_plane(h)).collect::<Vec<_>>(),
        [138, 138, 132, 132]
    );
    assert_eq!(
        (0..4).map(|h| c.spines_in_hall(h)).collect::<Vec<_>>(),
        [4_416, 4_416, 4_224, 4_224]
    );
    assert_eq!(c.spines() * c.faces(), spine_trunks);
    // A frame of 6 units and a spine of 2: 6 spines to a 48U rack, 736 and 704 racks.
    assert_eq!((c.frame_size(), c.frame_units(), c.spr()), (128, 6, 6));
    assert_eq!(
        (0..4).map(|h| c.spine_racks_in_hall(h)).collect::<Vec<_>>(),
        [736, 736, 704, 704]
    );
    let spine_racks: usize = (0..4).map(|h| c.spine_racks_in_hall(h)).sum();
    assert_eq!(spine_racks, 2_880);
    assert_eq!(node_racks + leaf_racks + eor_racks + spine_racks, 27_456);
    // 32 lanes of every node; 4 lanes of D faces of every leaf: exactly 1:1.
    assert_eq!(c.node_lanes(), 8_847_360);
    assert_eq!(c.uplink_lanes(), 8_847_360);
    // 15 patch cables and the like: cables of the whole design.
    let cables = c.node_lanes() / 4 + panels * MODULES * 4 + eor_parts * 4 + c.spines() * c.faces();
    assert_eq!(cables, 2_211_840 * 5);
    // The trunk stock covers 154.5 m with margin: one 175 m stock, a leaf-to-spine path of 205 m.
    assert_eq!(EOR_PATCH_MM + TRUNK_MM + FRAME_PATCH_MM, 205_000);
    assert_eq!(c.spine_floor(0), 4);
    assert_eq!(c.spine_floor(3), 7);
    // Cells of 64 pairs: 12 cells, 11 rounds of 6 matches.
    assert_eq!((c.cell(), c.cells(), c.m()), (64, 12, 6));
}

#[test]
fn any_two_row_pairs_of_a_plane_share_the_spines_the_covering_formula_gives() {
    // Enumerate the classes of the full design: two row pairs in different cells a, b share every
    // class whose round matches them, the classes c = T div 4 of the 90 trunks with c mod 11 equal
    // to their meeting round. The minimum is 8 (2 or 3 classes in each of spine halls 0 and 1, 2
    // in each of 2 and 3), two pairs of one cell share all 90.
    let c = FULL;
    let cells = c.cells();
    let mut min_all = usize::MAX;
    let mut min_hall = usize::MAX;
    let mut max_all = 0;
    for a in 0..cells {
        for b in a + 1..cells {
            let mut per_hall = [0usize; 4];
            for trunk in 0..c.tr() {
                let class = trunk / c.spine_halls;
                let (ka, sa) = round_robin(cells, class, a);
                let (kb, sb) = round_robin(cells, class, b);
                if ka == kb {
                    assert_ne!(sa, sb);
                    per_hall[trunk % c.spine_halls] += 1;
                }
            }
            let total: usize = per_hall.iter().sum();
            min_all = min_all.min(total);
            max_all = max_all.max(total);
            min_hall = min_hall.min(*per_hall.iter().min().unwrap());
        }
    }
    assert_eq!((min_all, min_hall), (8, 2));
    // A pair of cells meets in exactly one round of 11, and a round is class c mod 11: the classes
    // 0..22 of a spine hall give round 0 three times (c = 0, 11, 22) and any other twice (halls 2
    // and 3 have classes 0..21), so the most is 3 + 3 + 2 + 2.
    assert_eq!(max_all, 10);
    // After losing a spine hall every pair keeps at least 6.
    assert!(min_all - 2 >= 6);
}

// ---- Tests of the old fixture whose subjects remain (restored for the striped row) ----

#[test]
fn a_path_that_names_nothing_is_an_error_with_the_nearest_names() {
    let b = built_a();
    let error = graph_a()
        .graph
        .fail_scope(Some(&b.compiled.fabric), "DC/spine_halls[7]/hall")
        .unwrap_err()
        .to_string();
    assert!(error.contains("DC/spine_halls[7]/hall"), "{error}");
    assert!(error.contains("Nearest names"), "{error}");
}

#[test]
fn a_rack_with_more_trays_than_units_is_the_overflow_error_and_two_trays_at_one_unit_overlap() {
    let cfg = m(2);
    // One row-end rack of 8 planes holds PL * D parts in ceil(PL * D / 8) trays: 9 at RACKS 2.
    assert_eq!(cfg.trays_per_eor_rack(), 9);
    // The rack SKU states 2 units (a literal instead of the parameter) and holds 9 trays.
    let tight = stage(cfg, plain, |specs| {
        let rack = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "hyperscale.eor_rack.v1")
            .unwrap();
        rack["facts"]["rack_units"]["value"] = json!({"literal": 2});
    });
    let error = error_of(&tight);
    assert!(
        error.contains("racks[0]/rack") && error.contains("exceed") && error.contains("capacity 2"),
        "{error}"
    );
    // Two trays at one unit: tray x at U(1 + x / 2).
    let overlap = stage(
        cfg,
        |name, text| match name {
            "constraints.tcl" => text.replacen(
                "set_property RT_RACK_U [expr {1+$x}] [get_cells [format {trays[%d]/tray} $x]]",
                "set_property RT_RACK_U [expr {1+$x/2}] [get_cells [format {trays[%d]/tray} $x]]",
                1,
            ),
            _ => text,
        },
        |_| {},
    );
    let error = error_of(&overlap);
    assert!(error.contains("overlap"), "{error}");
    // The design guards its own tray count by name against the height it states.
    let guard = stage(
        cfg,
        |name, text| match name {
            "design.v" => text.replacen("RACK_UNITS=48,\n    PARTS", "RACK_UNITS=2,\n    PARTS", 1),
            _ => text,
        },
        |_| {},
    );
    let error = error_of(&guard);
    assert!(
        error.contains("rt_error_hs_row_end_rack_trays_exceed_the_rack_height"),
        "{error}"
    );
}

#[test]
fn a_module_beyond_the_positions_of_a_tray_is_refused_naming_the_part_and_the_tray() {
    // The row-end SKU states 7 positions but the design puts 8 parts in a tray.
    let seven = stage(m(2), plain, |specs| {
        let tray = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "hyperscale.tray_1u8.v1")
            .unwrap();
        tray["facts"]["module_positions"]["value"] = json!({"literal": 7});
    });
    let error = error_of(&seven);
    assert!(
        error.contains("trays[0]/tray holds at most 7 modules")
            && error.contains("slots[7]/part would be module 8"),
        "{error}"
    );
}
