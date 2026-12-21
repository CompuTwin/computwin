#![cfg(feature = "verilog")]
//! The striped row (RT-ARCH-814 decisions 35 and 36, step 4b.3i-vocab), verified by analysis: the
//! wiring of `examples/designs/striped-row-800g` is a closed form of its dimensions and the
//! product's lane links, checks and failure sets must equal it. No saved expansion is read.
//!
//! Node side. Node rack `r` of row `row`, node `n`, NIC `k`, breakout `b`, lane `y`: trunk position
//! `p = 2k + b`; rear position `q = NODES (r mod 2) + n`; shuffle module `m = q div 4` of panel
//! `j = r div 2`, in face `i = q mod 4`; out face `o = (i + y) mod 4`; plane `P = 4p + o`; leaf rack
//! `p div 2`, group `p mod 2`, leaf `o`; down face `(NODES / 2) j + m`, lane position `i`.
//!
//! Row end. Row pair `w = row div 2`, in face `i = row mod 2`. The leaf of plane `P` has up face `t`
//! (0..U, U = D = RACKS NODES / 4); part `P U + t` sits in tray `(P U + t) div 8`, slot
//! `(P U + t) mod 8`; lane `z` of the up face leaves on out face `o2 = (i + z) mod 2` at position
//! `2i + z div 2` as trunk `T = 2t + o2`, to spine hall `T mod HALLS`, spine `T div HALLS`, face `w`.
use fabric_model::optical::{
    ConstraintMode, FiberGrade, FiberState, LinkState, OpticalBudgets, PolarityState,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example() -> PathBuf {
    root().join("examples/designs/striped-row-800g")
}

const SPEC: &str = "specifications/configured/striped-row-800g.json";

#[derive(Debug, Clone, Copy)]
struct Dim {
    rows: usize,
    racks: usize,
    nodes: usize,
    nics: usize,
    halls: usize,
}

const DEFAULT: Dim = Dim {
    rows: 2,
    racks: 2,
    nodes: 6,
    nics: 1,
    halls: 4,
};

impl Dim {
    fn planes(&self) -> usize {
        8 * self.nics
    }
    fn mods(&self) -> usize {
        self.nodes / 2
    }
    /// Down faces per leaf, equal to its up faces.
    fn d(&self) -> usize {
        self.racks / 2 * self.mods()
    }
    fn pairs(&self) -> usize {
        self.rows / 2
    }
    fn trunks(&self) -> usize {
        2 * self.d()
    }
    /// Spines per plane in spine hall `h`.
    fn spines_in(&self, h: usize) -> usize {
        self.trunks() / self.halls + usize::from(h < self.trunks() % self.halls)
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn spec_value() -> Value {
    serde_json::from_str(&fs::read_to_string(root().join(SPEC)).unwrap()).unwrap()
}

/// The example in a temporary directory with the parameters of `dim`, its design text,
/// constraints and specification rewritten.
fn variant(
    dim: Dim,
    design: impl Fn(String) -> String,
    constraints: impl Fn(String) -> String,
    spec: impl Fn(&mut Value),
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_dir(&example(), temp.path());
    let mut text = fs::read_to_string(temp.path().join("design.v")).unwrap();
    for (name, value, old) in [
        ("ROWS", dim.rows, DEFAULT.rows),
        ("RACKS", dim.racks, DEFAULT.racks),
        ("NODES", dim.nodes, DEFAULT.nodes),
        ("NICS", dim.nics, DEFAULT.nics),
        ("SPINE_HALLS", dim.halls, DEFAULT.halls),
    ] {
        let from = format!("localparam {name}={old};");
        assert!(text.contains(&from), "{from}");
        text = text.replace(&from, &format!("localparam {name}={value};"));
    }
    fs::write(temp.path().join("design.v"), design(text)).unwrap();
    let text = fs::read_to_string(temp.path().join("constraints.tcl")).unwrap();
    fs::write(temp.path().join("constraints.tcl"), constraints(text)).unwrap();
    let mut value = spec_value();
    spec(&mut value);
    fs::write(
        temp.path().join("spec.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join("design.json")).unwrap())
            .unwrap();
    manifest["specifications"] = json!(["spec.json"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

fn mutated(design: impl Fn(String) -> String) -> tempfile::TempDir {
    variant(DEFAULT, design, |c| c, |_| {})
}

fn with_spec(spec: impl Fn(&mut Value)) -> tempfile::TempDir {
    variant(DEFAULT, |d| d, |c| c, spec)
}

#[derive(Debug)]
struct StripedModel {
    fabric: fabric_model::FabricDef,
    optical_budgets: fabric_model::optical::OpticalBudgets,
    latency_bounds: fabric_model::latency::LatencyBounds,
}

fn compile_entry(entry: &Path, mode: ConstraintMode) -> anyhow::Result<StripedModel> {
    use fabric_engine::model_store::physical;
    let archive = tempfile::tempdir()?;
    let has_domains = std::fs::read_to_string(entry.parent().unwrap().join("constraints.tcl"))
        .unwrap_or_default()
        .contains("create_network_domain");
    physical::build_archive_with(
        entry,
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
    Ok(StripedModel {
        fabric: stored.fabric()?,
        optical_budgets: stored.optical_budgets()?,
        latency_bounds: stored
            .latency_bounds()?
            .unwrap_or_else(|| fabric_model::latency::LatencyBounds::none(mode)),
    })
}

fn compile_in(dir: &tempfile::TempDir, mode: ConstraintMode) -> anyhow::Result<StripedModel> {
    compile_entry(&dir.path().join("design.v"), mode)
}

fn error_of(dir: &tempfile::TempDir) -> String {
    format!("{:#}", compile_in(dir, ConstraintMode::Strict).unwrap_err())
}

fn compile_example() -> StripedModel {
    compile_entry(&example().join("design.v"), ConstraintMode::Strict).unwrap()
}

fn compile_dim(dim: Dim) -> StripedModel {
    let dir = variant(dim, |d| d, |c| c, |_| {});
    compile_in(&dir, ConstraintMode::Strict).unwrap()
}

/// The first number after `key` in `path`.
fn num(path: &str, key: &str) -> usize {
    let at = path.find(key).unwrap_or_else(|| panic!("{key} in {path}")) + key.len();
    path[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

// ---- The closed forms ----

/// One lane link from a node to its leaf.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct NodeLane {
    row: usize,
    rack: usize,
    node: usize,
    nic: usize,
    breakout: usize,
    lane: usize,
    leaf_rack: usize,
    group: usize,
    leaf: usize,
    face: usize,
    position: usize,
    cables: BTreeSet<String>,
}

fn node_lanes(fabric: &fabric_model::FabricDef) -> Vec<NodeLane> {
    let mut result: Vec<_> = fabric.connections.iter().filter_map(node_lane_of).collect();
    result.sort();
    result
}

fn node_lane_of(c: &fabric_model::ConnectionDef) -> Option<NodeLane> {
    {
        let (node, leaf) = if c.src_path.contains("/node/n") && c.dst_path.contains("/leaf/d") {
            (&c.src_path, &c.dst_path)
        } else if c.dst_path.contains("/node/n") && c.src_path.contains("/leaf/d") {
            (&c.dst_path, &c.src_path)
        } else {
            return None;
        };
        let terminal = node.rsplit('/').next().unwrap(); // n<f>_<y>, face f = 2k + b
        let (face, lane) = terminal[1..].split_once('_').unwrap();
        let face: usize = face.parse().unwrap();
        let (nic, breakout) = (face / 2, face % 2);
        let leaf_terminal = leaf.rsplit('/').next().unwrap(); // d<face>_<position>
        let (lface, position) = leaf_terminal[1..].split_once('_').unwrap();
        Some(NodeLane {
            row: num(node, "rows["),
            rack: num(node, "node_racks["),
            node: num(node, "nodes["),
            nic,
            breakout,
            lane: lane.parse().unwrap(),
            leaf_rack: num(leaf, "leaf_racks["),
            group: num(leaf, "groups["),
            leaf: num(leaf, "leaves["),
            face: lface.parse().unwrap(),
            position: position.parse().unwrap(),
            cables: c.segment_cable_ids.iter().cloned().collect(),
        })
    }
}

fn expected_node_lanes(dim: Dim) -> Vec<NodeLane> {
    let mut result = Vec::new();
    for row in 0..dim.rows {
        for r in 0..dim.racks {
            for n in 0..dim.nodes {
                for k in 0..dim.nics {
                    for b in 0..2 {
                        for y in 0..4 {
                            let p = 2 * k + b;
                            let q = dim.nodes * (r % 2) + n;
                            let (j, m, i) = (r / 2, q / 4, q % 4);
                            let o = (i + y) % 4;
                            let node = format!("site/rows[{row}]/row/node_racks[{r}]/rack");
                            let group = format!(
                                "site/rows[{row}]/row/leaf_racks[{}]/rack/groups[{}]/group",
                                p / 2,
                                p % 2
                            );
                            let cables = [
                                format!("{node}/trunks[{p}]/trunk/cables[{n}]/cable"),
                                format!("{group}/panels[{j}]/tray/slots[{m}]/legs[{o}]/patch"),
                            ];
                            result.push(NodeLane {
                                row,
                                rack: r,
                                node: n,
                                nic: k,
                                breakout: b,
                                lane: y,
                                leaf_rack: p / 2,
                                group: p % 2,
                                leaf: o,
                                face: dim.mods() * j + m,
                                position: i,
                                cables: cables.into_iter().collect(),
                            });
                        }
                    }
                }
            }
        }
    }
    result.sort();
    result
}

/// One lane link from a leaf up face to a spine.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct UpLane {
    row: usize,
    plane: usize,
    face: usize,
    lane: usize,
    hall: usize,
    spine: usize,
    spine_face: usize,
    position: usize,
    cables: BTreeSet<String>,
}

fn up_lanes(fabric: &fabric_model::FabricDef) -> Vec<UpLane> {
    let mut result: Vec<_> = fabric.connections.iter().filter_map(up_lane_of).collect();
    result.sort();
    result
}

fn up_lane_of(c: &fabric_model::ConnectionDef) -> Option<UpLane> {
    {
        let (spine, leaf) = if c.src_path.contains("/spine/s") && c.dst_path.contains("/leaf/u") {
            (&c.src_path, &c.dst_path)
        } else if c.dst_path.contains("/spine/s") && c.src_path.contains("/leaf/u") {
            (&c.dst_path, &c.src_path)
        } else {
            return None;
        };
        let terminal = leaf.rsplit('/').next().unwrap(); // u<face>_<lane>
        let (face, lane) = terminal[1..].split_once('_').unwrap();
        let sp = spine.rsplit('/').next().unwrap(); // s<face>_<position>
        let (spine_face, position) = sp[1..].split_once('_').unwrap();
        // The plane of a leaf: its rack, group and leaf index.
        let plane =
            4 * (2 * num(leaf, "leaf_racks[") + num(leaf, "groups[")) + num(leaf, "leaves[");
        Some(UpLane {
            row: num(leaf, "rows["),
            plane,
            face: face.parse().unwrap(),
            lane: lane.parse().unwrap(),
            hall: num(spine, "halls["),
            spine: num(spine, "spines["),
            spine_face: spine_face.parse().unwrap(),
            position: position.parse().unwrap(),
            cables: c.segment_cable_ids.iter().cloned().collect(),
        })
    }
}

fn expected_up_lanes(dim: Dim) -> Vec<UpLane> {
    let (u, mut result) = (dim.d(), Vec::new());
    for row in 0..dim.rows {
        let (w, i) = (row / 2, row % 2);
        for plane in 0..dim.planes() {
            for t in 0..u {
                for z in 0..4 {
                    let o2 = (i + z) % 2;
                    let trunk = 2 * t + o2;
                    let hall = trunk % dim.halls;
                    let spine = trunk / dim.halls;
                    let idx = plane * u + t;
                    let part = format!(
                        "site/pairs[{w}]/eor/trays[{}]/tray/slots[{}]",
                        idx / 8,
                        idx % 8
                    );
                    let cables = [
                        format!("{part}/patches[{i}]/patch"),
                        format!("{part}/trunks[{o2}]/trunk"),
                        format!("site/halls[{hall}]/hall/planes[{plane}]/rack/spines[{spine}]/faces[{w}]/patch"),
                    ];
                    result.push(UpLane {
                        row,
                        plane,
                        face: t,
                        lane: z,
                        hall,
                        spine,
                        spine_face: w,
                        position: 2 * i + z / 2,
                        cables: cables.into_iter().collect(),
                    });
                }
            }
        }
    }
    result.sort();
    result
}

#[test]
fn every_node_lane_link_equals_the_closed_form() {
    let native = compile_example();
    let found = node_lanes(&native.fabric);
    assert_eq!(found.len(), 2 * 2 * 6 * 8);
    assert_eq!(found, expected_node_lanes(DEFAULT));
}

#[test]
fn every_uplink_lane_equals_the_closed_form() {
    let native = compile_example();
    let found = up_lanes(&native.fabric);
    assert_eq!(found.len(), 2 * 8 * 3 * 4);
    assert_eq!(found, expected_up_lanes(DEFAULT));
}

#[test]
fn the_closed_forms_hold_with_two_nics_four_rows_and_two_spine_halls() {
    for dim in [
        Dim { nics: 2, ..DEFAULT },
        Dim {
            rows: 4,
            halls: 2,
            ..DEFAULT
        },
        Dim {
            racks: 4,
            nodes: 4,
            ..DEFAULT
        },
    ] {
        let native = compile_dim(dim);
        assert_eq!(
            node_lanes(&native.fabric),
            expected_node_lanes(dim),
            "{dim:?}"
        );
        assert_eq!(up_lanes(&native.fabric), expected_up_lanes(dim), "{dim:?}");
    }
}

#[test]
fn each_nodes_lanes_are_on_distinct_planes_and_each_leaf_has_one_lane_from_every_node() {
    let dim = DEFAULT;
    let found = node_lanes(&compile_example().fabric);
    let mut planes: BTreeMap<(usize, usize, usize), BTreeSet<usize>> = BTreeMap::new();
    let mut leaves: BTreeMap<(usize, usize, usize, usize), Vec<(usize, usize, usize)>> =
        BTreeMap::new();
    for l in &found {
        let plane = 4 * (2 * l.leaf_rack + l.group) + l.leaf;
        assert!(planes
            .entry((l.row, l.rack, l.node))
            .or_default()
            .insert(plane));
        leaves
            .entry((l.row, l.leaf_rack, l.group, l.leaf))
            .or_default()
            .push((l.rack, l.node, l.face));
    }
    assert_eq!(planes.len(), dim.rows * dim.racks * dim.nodes);
    assert!(planes.values().all(|p| p.len() == 8 * dim.nics));
    assert_eq!(leaves.len(), dim.rows * dim.planes());
    for (leaf, from) in &leaves {
        let nodes: BTreeSet<_> = from.iter().map(|(r, n, _)| (*r, *n)).collect();
        assert_eq!(
            nodes.len(),
            dim.racks * dim.nodes,
            "{leaf:?}: every node of the row once"
        );
        assert_eq!(
            from.len(),
            dim.racks * dim.nodes,
            "{leaf:?}: exactly one lane each"
        );
        // Whole faces: D faces of four lanes, every face full.
        let mut faces: BTreeMap<usize, usize> = BTreeMap::new();
        for (_, _, f) in from {
            *faces.entry(*f).or_default() += 1;
        }
        assert_eq!(faces.len(), dim.d());
        assert!(faces.values().all(|n| *n == 4), "{leaf:?}: {faces:?}");
    }
}

#[test]
fn the_four_nodes_of_one_shuffle_module_share_a_leaf_face() {
    let found = node_lanes(&compile_example().fabric);
    let mut by_face: BTreeMap<(usize, usize, usize), BTreeSet<(usize, usize)>> = BTreeMap::new();
    for l in &found {
        by_face
            .entry((l.row, l.leaf_rack * 100 + l.group * 10 + l.leaf, l.face))
            .or_default()
            .insert((l.rack, l.node));
    }
    for (face, nodes) in by_face {
        assert_eq!(nodes.len(), 4, "{face:?}");
    }
}

// ---- Row end and spines ----

#[test]
fn the_odd_face_count_leaves_no_face_unused_and_no_lane_dangling() {
    let dim = DEFAULT;
    assert_eq!(dim.d() % 2, 1, "the default exercises an odd count");
    let found = up_lanes(&compile_example().fabric);
    let mut lanes: BTreeMap<(usize, usize), BTreeSet<(usize, usize)>> = BTreeMap::new();
    for l in &found {
        lanes
            .entry((l.row, l.plane))
            .or_default()
            .insert((l.face, l.lane));
    }
    assert_eq!(lanes.len(), dim.rows * dim.planes());
    for (leaf, set) in lanes {
        // Every one of the D = U faces carries all four lanes.
        assert_eq!(set.len(), dim.d() * 4, "{leaf:?}");
        assert_eq!(
            set,
            (0..dim.d())
                .flat_map(|f| (0..4).map(move |z| (f, z)))
                .collect()
        );
    }
    // Up lanes equal down lanes: exactly 1:1.
    assert_eq!(found.len(), node_lanes(&compile_example().fabric).len());
}

#[test]
fn a_trunk_carries_two_lanes_from_each_rows_leaf_and_a_face_goes_to_two_trunks_and_two_halls() {
    let dim = DEFAULT;
    let found = up_lanes(&compile_example().fabric);
    let mut trunks: BTreeMap<String, Vec<&UpLane>> = BTreeMap::new();
    for l in &found {
        let trunk = l.cables.iter().find(|c| c.contains("/trunks[")).unwrap();
        trunks.entry(trunk.clone()).or_default().push(l);
    }
    assert_eq!(trunks.len(), dim.pairs() * dim.planes() * dim.trunks());
    for (trunk, carried) in &trunks {
        assert_eq!(carried.len(), 4, "{trunk}");
        for row in 0..2 {
            assert_eq!(
                carried.iter().filter(|l| l.row == row).count(),
                2,
                "{trunk}"
            );
        }
        let at: BTreeSet<_> = carried
            .iter()
            .map(|l| (l.hall, l.spine, l.spine_face))
            .collect();
        assert_eq!(at.len(), 1, "{trunk}: one spine face");
    }
    let mut faces: BTreeMap<(usize, usize, usize), (BTreeSet<String>, BTreeSet<usize>)> =
        BTreeMap::new();
    for l in &found {
        let entry = faces.entry((l.row, l.plane, l.face)).or_default();
        entry.0.insert(
            l.cables
                .iter()
                .find(|c| c.contains("/trunks["))
                .unwrap()
                .clone(),
        );
        entry.1.insert(l.hall);
    }
    for ((row, plane, face), (face_trunks, halls)) in &faces {
        assert_eq!(face_trunks.len(), 2, "{row}/{plane}/{face}");
        assert_eq!(halls.len(), 2, "{row}/{plane}/{face}");
        // With four halls, consecutive faces alternate the pairs {0, 1} and {2, 3}.
        let want: BTreeSet<usize> = if face % 2 == 0 {
            [0, 1].into()
        } else {
            [2, 3].into()
        };
        assert_eq!(halls, &want, "{row}/{plane}/{face}");
    }
}

#[test]
fn every_leaf_reaches_each_spine_of_its_trunk_and_every_pair_of_leaves_shares_a_spine() {
    let dim = DEFAULT;
    let found = up_lanes(&compile_example().fabric);
    let mut reach: BTreeMap<(usize, usize), BTreeSet<(usize, usize)>> = BTreeMap::new();
    for l in &found {
        reach
            .entry((l.row, l.plane))
            .or_default()
            .insert((l.hall, l.spine));
    }
    for plane in 0..dim.planes() {
        let spines_of_plane: usize = (0..dim.halls).map(|h| dim.spines_in(h)).sum();
        assert_eq!(
            spines_of_plane,
            dim.trunks(),
            "one spine per trunk of a pair"
        );
        let a = &reach[&(0, plane)];
        let b = &reach[&(1, plane)];
        assert_eq!(a.len(), dim.trunks());
        assert_eq!(a, b, "the two leaves of a pair share every spine");
    }
    // Spine counts per hall.
    let spines: BTreeSet<(usize, usize, usize)> =
        found.iter().map(|l| (l.hall, l.plane, l.spine)).collect();
    for h in 0..dim.halls {
        for plane in 0..dim.planes() {
            assert_eq!(
                spines.iter().filter(|s| s.0 == h && s.1 == plane).count(),
                dim.spines_in(h)
            );
        }
    }
}

#[test]
fn every_node_to_spine_lane_path_has_the_same_total_cable_length() {
    let native = compile_example();
    let mut lengths = BTreeSet::new();
    let mut classes = BTreeSet::new();
    for c in &native.fabric.connections {
        let nm = c.length_nm.map(|l| l.nm());
        if c.src_path.contains("/node/n") || c.dst_path.contains("/node/n") {
            classes.insert(("node", nm));
        } else if c.src_path.contains("/spine/") || c.dst_path.contains("/spine/") {
            classes.insert(("up", nm));
        } else {
            continue;
        }
        lengths.insert(nm);
    }
    // Node to leaf: trunk 20 m + panel patch 2 m; leaf to spine: 2 m + 100 m + 3 m.
    assert_eq!(
        classes,
        BTreeSet::from([
            ("node", Some(22_000_000_000)),
            ("up", Some(105_000_000_000))
        ])
    );
    // Hence node to spine over a leaf is 127 m on every path of every plane.
}

#[test]
fn hop_bound_holds_at_the_two_switch_hop_figure_and_one_fewer_is_refused() {
    // Leaf, spine, leaf: NIC, leaf, spine, leaf, NIC is four lane links and three forwarding
    // devices of two internal hops each, 10 graph edges.
    compile_example();
    let tight = variant(
        DEFAULT,
        |d| d,
        |c| c.replace("RT_MAX_HOP_COUNT 10", "RT_MAX_HOP_COUNT 9"),
        |_| {},
    );
    let error = error_of(&tight);
    assert!(
        error.contains("is 10 graph-edge hops, exceeding 9"),
        "{error}"
    );
    let one_switch = variant(
        DEFAULT,
        |d| d,
        |c| c.replace("RT_MAX_HOP_COUNT 10", "RT_MAX_HOP_COUNT 1"),
        |_| {},
    );
    assert!(error_of(&one_switch).contains("exceeding 1"));
}

// ---- Guards and mutations ----

#[test]
fn the_guards_refuse_by_name() {
    for (dim, name) in [
        (
            Dim {
                nodes: 5,
                ..DEFAULT
            },
            "rt_error_striped_row_positions_per_panel_must_be_a_multiple_of_4",
        ),
        (
            Dim {
                racks: 3,
                ..DEFAULT
            },
            "rt_error_striped_row_racks_per_row_must_be_even",
        ),
        (
            Dim {
                halls: 3,
                ..DEFAULT
            },
            "rt_error_striped_row_spine_halls_must_be_2_or_4",
        ),
        (
            Dim { nics: 5, ..DEFAULT },
            "rt_error_striped_row_nics_must_be_1_to_4",
        ),
        (
            Dim { rows: 3, ..DEFAULT },
            "rt_error_striped_row_rows_must_be_2_or_4",
        ),
    ] {
        let dir = variant(dim, |d| d, |c| c, |_| {});
        let error = error_of(&dir);
        assert!(error.contains(name), "{dim:?}: {error}");
    }
}

/// The constraints without the plane domains, which a rewired design would violate by design.
fn without_plane_domains(constraints: String) -> String {
    let at = constraints.find("# The row's piece of plane P").unwrap();
    constraints[..at].to_owned()
}

#[test]
fn a_shuffle_map_changed_moves_the_lanes() {
    // The 4 x 4 part with the identity map: no lane changes plane, so the closed form fails.
    let dir = with_spec(|spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "striped-row.shuffle.v1" {
                c["panel"]["wiring"]["mapping"] = json!((0..16).collect::<Vec<_>>());
            }
        }
    });
    // With the plane domains in force the build is refused: a leaf is no longer one plane.
    assert!(error_of(&dir).contains("unreachable"));
    let dir = variant(
        DEFAULT,
        |d| d,
        without_plane_domains,
        |spec| {
            for c in spec["components"].as_array_mut().unwrap() {
                if c["id"] == "striped-row.shuffle.v1" {
                    c["panel"]["wiring"]["mapping"] = json!((0..16).collect::<Vec<_>>());
                }
            }
        },
    );
    let native = compile_in(&dir, ConstraintMode::Strict).unwrap();
    assert_ne!(node_lanes(&native.fabric), expected_node_lanes(DEFAULT));
    // A non-bijective map is refused.
    let bad = with_spec(|spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "striped-row.shuffle-2x2.v1" {
                c["panel"]["wiring"]["mapping"] = json!([0, 4, 1, 5, 6, 2, 7, 7]);
            }
        }
    });
    assert!(compile_in(&bad, ConstraintMode::Strict).is_err());
}

#[test]
fn two_node_cables_swapped_on_a_panel_move_exactly_their_lanes() {
    // Node 0 and node 1 of rack 0 trade rear positions: their trunk connectors land on each
    // other's shuffle in faces, so the lanes of exactly those two nodes change leaf.
    let dir = mutated(|d| {
        d.replace(
            "sr_lane_cable #(.LENGTH_MM(LENGTH_MM)) cable(.a(near[n*4+:4]),.b(far[n*4+:4]));",
            "sr_lane_cable #(.LENGTH_MM(LENGTH_MM)) cable(.a(near[n*4+:4]),.b(far[(n==0 ? 1 : n==1 ? 0 : n)*4+:4]));",
        )
    });
    assert!(
        error_of(&dir).contains("unreachable"),
        "the plane domain refuses it"
    );
    let dir = variant(
        DEFAULT,
        |d| {
            d.replace(
                "sr_lane_cable #(.LENGTH_MM(LENGTH_MM)) cable(.a(near[n*4+:4]),.b(far[n*4+:4]));",
                "sr_lane_cable #(.LENGTH_MM(LENGTH_MM)) cable(.a(near[n*4+:4]),.b(far[(n==0 ? 1 : n==1 ? 0 : n)*4+:4]));",
            )
        },
        without_plane_domains,
        |_| {},
    );
    let native = compile_in(&dir, ConstraintMode::Strict).unwrap();
    let found = node_lanes(&native.fabric);
    let want = expected_node_lanes(DEFAULT);
    let changed: Vec<_> = found.iter().filter(|l| !want.contains(l)).collect();
    // Every rack's nodes 0 and 1, both rows, all NIC lanes (8 each) move.
    assert!(!changed.is_empty());
    assert!(changed.iter().all(|l| l.node < 2), "{changed:?}");
    assert_eq!(changed.len(), 2 * 2 * 2 * 8);
}

// ---- Optical, fiber, polarity, latency ----

fn leaf_class(budgets: &OpticalBudgets) -> Vec<&fabric_model::optical::OpticalClass> {
    budgets
        .classes
        .iter()
        .filter(|c| c.from.specification == "striped-row.leaf.v1")
        .collect()
}

fn node_class(budgets: &OpticalBudgets) -> Vec<&fabric_model::optical::OpticalClass> {
    budgets
        .classes
        .iter()
        .filter(|c| c.from.specification.starts_with("striped-row.computer"))
        .collect()
}

#[test]
fn every_link_is_within_budget_matched_and_correct() {
    let compiled = compile_example();
    let budgets = &compiled.optical_budgets;
    assert_eq!(budgets.constraints, ConstraintMode::Strict);
    let lanes = 192u64;
    let node = node_class(budgets);
    let up = leaf_class(budgets);
    assert_eq!(
        node.iter().map(|c| c.links).sum::<u64>(),
        lanes,
        "{node:#?}"
    );
    assert_eq!(up.iter().map(|c| c.links).sum::<u64>(), lanes, "{up:#?}");
    for class in node.iter().chain(up.iter()) {
        assert_eq!(class.state, LinkState::WithinBudget, "{class:#?}");
        assert_eq!(class.fiber, FiberState::Matched);
        assert_eq!(class.worst_grade, Some(FiberGrade::Os2));
        assert_eq!(class.polarity, PolarityState::Correct);
        assert!(class.unstated.is_empty(), "{:?}", class.unstated);
    }
    assert_eq!(budgets.findings().count(), 0);
    // Loss by formula. Node to leaf: trunk 20 m + patch 2 m at 0.4 dB per km, mated pairs: the
    // part has two (front and back) and each cable end on a device is one more per device face.
    let loss = |class: &fabric_model::optical::OpticalClass| class.loss_mdb;
    let len = |class: &fabric_model::optical::OpticalClass| class.length_nm;
    for class in &node {
        assert_eq!(len(class), 22_000_000_000);
        // 2 mated pairs of the 4 x 4 part (350 each) + 9 (0.4 dB/km: 20 m -> 8, 2 m -> 1, rounded up per cable).
        assert_eq!(loss(class), 2 * 350 + 9);
        assert_eq!(class.margin_mdb, Some(3000 - 709));
    }
    for class in &up {
        assert_eq!(len(class), 105_000_000_000);
        // 2 pairs of the two-face part + 1 of the frame (350 each) + 43 (2 m -> 1, 100 m -> 40, 3 m -> 2).
        assert_eq!(loss(class), 3 * 350 + 43);
        assert_eq!(class.margin_mdb, Some(3000 - 1093));
    }
}

#[test]
fn the_mpo12_profile_and_the_manufactured_cable_types_used() {
    // The design uses MPO12 four-lane cables of manufactured type A (straight) everywhere, the
    // only type the built-in profile keeps lane for lane; the part crosses its fiber, one
    // crossing per lane link. RT-ARCH-817's open follow-up (the real DR4 layout may want Type B)
    // is unchanged.
    let spec = spec_value();
    let cable = spec["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "striped-row.lane-cable.v1")
        .unwrap();
    assert_eq!(cable["cable"]["polarity"], "type_a");
    // The connector of each end is its terminal's (RT-ARCH-974).
    assert!(cable["cable"].get("connector").is_none());
    assert!(cable["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .all(|terminal| terminal["connector"] == "Mpo12"));
}

#[test]
fn removing_one_fact_makes_exactly_the_affected_links_unknown() {
    // The row-end part's fiber map: only the leaf to spine links cross it unstated.
    let dir = with_spec(|spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "striped-row.shuffle-2x2.v1" {
                c["panel"].as_object_mut().unwrap().remove("fiber_map");
            }
        }
    });
    let compiled = compile_in(&dir, ConstraintMode::Strict).unwrap();
    let budgets = &compiled.optical_budgets;
    assert!(leaf_class(budgets)
        .iter()
        .all(|c| c.polarity == PolarityState::Unknown));
    assert!(node_class(budgets)
        .iter()
        .all(|c| c.polarity == PolarityState::Correct));
    // The 4 x 4 part's fiber type: only the node to leaf links.
    let dir = with_spec(|spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "striped-row.shuffle.v1" {
                c["panel"].as_object_mut().unwrap().remove("fiber");
            }
        }
    });
    let compiled = compile_in(&dir, ConstraintMode::Strict).unwrap();
    let budgets = &compiled.optical_budgets;
    assert!(node_class(budgets)
        .iter()
        .all(|c| c.fiber == FiberState::Unknown));
    assert!(leaf_class(budgets)
        .iter()
        .all(|c| c.fiber == FiberState::Matched));
    // The node optic's reach is unstated: its links are unknown, never passing.
    let dir = with_spec(|spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"]
                .as_str()
                .unwrap()
                .starts_with("striped-row.computer")
            {
                c["modes"][0].as_object_mut().unwrap().remove("reach");
            }
        }
    });
    let compiled = compile_in(&dir, ConstraintMode::Warn).unwrap();
    let budgets = &compiled.optical_budgets;
    assert!(node_class(budgets)
        .iter()
        .all(|c| c.state == LinkState::Unknown));
    assert!(leaf_class(budgets)
        .iter()
        .all(|c| c.state == LinkState::WithinBudget));
}

#[test]
fn a_wrong_cable_type_is_refused_and_a_multimode_cord_is_a_type_mismatch() {
    let dir = with_spec(|spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "striped-row.lane-cable.v1" {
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
fn the_worst_latency_equals_the_closed_formula_and_is_within_the_bound() {
    let compiled = compile_example();
    assert_eq!(compiled.latency_bounds.domains.len(), DEFAULT.planes());
    // Cables at 5 ns per meter, 7 microseconds per switch, 0 inside parts. Furthest nodes of a
    // plane sit in different rows: NIC, 22 m, leaf, 105 m, spine, 105 m, leaf, 22 m, NIC.
    let want: u64 = 3 * 7_000_000 + 2 * (22 + 105) * 5_000;
    for domain in &compiled.latency_bounds.domains {
        assert!(domain.exact, "{}", domain.domain);
        assert_eq!(domain.worst_ps, want, "{}", domain.domain);
        assert_eq!(domain.max_ps, 30_000_000);
    }
}

#[test]
fn removing_a_latency_fact_makes_the_domains_unknown() {
    let dir = with_spec(|spec| {
        for c in spec["components"].as_array_mut().unwrap() {
            if c["id"] == "striped-row.shuffle.v1" {
                c["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("internal_latency");
            }
        }
    });
    let compiled = compile_in(&dir, ConstraintMode::Warn).unwrap();
    assert!(compiled.latency_bounds.domains.iter().all(|d| !d.exact));
}

// ---- Failure units by path ----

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

/// What a failure takes down: the node lanes and the uplink lanes, each a lane link whose edge
/// or endpoint failed.
struct Lost {
    node: Vec<NodeLane>,
    up: Vec<UpLane>,
}

fn lost_by(
    graph: &Graph,
    fabric: &fabric_model::FabricDef,
    failure: &fabric_graph::FailureSet,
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
        lost.node.extend(node_lane_of(c));
        lost.up.extend(up_lane_of(c));
    }
    lost.node.sort();
    lost.up.sort();
    lost
}

fn scope(graph: &Graph, fabric: &fabric_model::FabricDef, path: &str) -> Lost {
    let unit = graph.graph.fail_scope(Some(fabric), path).unwrap();
    lost_by(graph, fabric, &unit.failure)
}

fn per_node(lost: &Lost) -> BTreeMap<(usize, usize, usize), usize> {
    lost.node.iter().fold(BTreeMap::new(), |mut acc, l| {
        *acc.entry((l.row, l.rack, l.node)).or_default() += 1;
        acc
    })
}

fn per_leaf_down(lost: &Lost) -> BTreeMap<(usize, usize, usize, usize), usize> {
    lost.node.iter().fold(BTreeMap::new(), |mut acc, l| {
        *acc.entry((l.row, l.leaf_rack, l.group, l.leaf))
            .or_default() += 1;
        acc
    })
}

fn per_leaf_up(lost: &Lost) -> BTreeMap<(usize, usize), usize> {
    lost.up.iter().fold(BTreeMap::new(), |mut acc, l| {
        *acc.entry((l.row, l.plane)).or_default() += 1;
        acc
    })
}

const D: usize = 3; // RACKS / 2 * NODES / 2 of the defaults

#[test]
fn one_node_cable_fails_one_breakout_of_one_node() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = scope(
        &graph,
        &native.fabric,
        "site/rows[1]/row/node_racks[1]/rack/trunks[1]/trunk/cables[2]/cable",
    );
    assert_eq!(lost.node.len(), 4);
    assert_eq!(per_node(&lost), BTreeMap::from([((1, 1, 2), 4)]));
    // Its four lanes are one on each of the four leaves of group 1.
    assert_eq!(per_leaf_down(&lost).len(), 4);
    assert!(lost.up.is_empty());
}

#[test]
fn one_trunk_fails_one_breakout_of_every_node_of_its_rack() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = scope(
        &graph,
        &native.fabric,
        "site/rows[0]/row/node_racks[1]/rack/trunks[1]/trunk",
    );
    assert_eq!(lost.node.len(), DEFAULT.nodes * 4);
    let nodes = per_node(&lost);
    assert_eq!(nodes.len(), DEFAULT.nodes);
    assert!(
        nodes
            .iter()
            .all(|((row, rack, _), n)| (*row, *rack, *n) == (0, 1, 4)),
        "{nodes:?}"
    );
    // Each of the four leaves of group 1 loses one lane per node of the rack.
    let leaves = per_leaf_down(&lost);
    assert_eq!(leaves.len(), 4);
    assert!(leaves.values().all(|n| *n == DEFAULT.nodes));
}

#[test]
fn one_shuffle_module_fails_four_nodes_one_lane_each_on_four_leaves() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = scope(
        &graph,
        &native.fabric,
        "site/rows[0]/row/leaf_racks[0]/rack/groups[0]/group/panels[0]/tray/slots[1]/part",
    );
    // Module 1: rear positions 4..8, four nodes by 4 lanes: 16 lanes, 4 per leaf.
    assert_eq!(lost.node.len(), 16);
    assert!(per_node(&lost).values().all(|n| *n == 4));
    assert_eq!(per_node(&lost).len(), 4);
    assert_eq!(per_leaf_down(&lost).len(), 4);
    assert!(per_leaf_down(&lost).values().all(|n| *n == 4));
    assert!(lost
        .node
        .iter()
        .all(|l| l.face == 1 && (4..8).contains(&(DEFAULT.nodes * (l.rack % 2) + l.node))));
}

#[test]
fn one_panel_tray_fails_every_node_of_the_row_one_breakout_and_every_leaf_of_its_group_its_down_lanes(
) {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = scope(
        &graph,
        &native.fabric,
        "site/rows[1]/row/leaf_racks[0]/rack/groups[1]/group/panels[0]/tray",
    );
    let nodes = DEFAULT.racks * DEFAULT.nodes;
    assert_eq!(lost.node.len(), nodes * 4);
    assert!(per_node(&lost).values().all(|n| *n == 4));
    assert_eq!(per_node(&lost).len(), nodes);
    assert!(per_leaf_down(&lost).values().all(|n| *n == nodes));
    assert_eq!(per_leaf_down(&lost).len(), 4);
}

#[test]
fn one_group_fails_a_breakout_of_every_node_and_its_four_leaves_uplinks() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = scope(
        &graph,
        &native.fabric,
        "site/rows[0]/row/leaf_racks[0]/rack/groups[1]/group",
    );
    let nodes = DEFAULT.racks * DEFAULT.nodes;
    assert_eq!(lost.node.len(), nodes * 4);
    assert_eq!(lost.up.len(), 4 * D * 4);
    assert!(per_leaf_up(&lost).values().all(|n| *n == D * 4));
    assert_eq!(per_leaf_up(&lost).len(), 4);
}

#[test]
fn one_leaf_costs_every_node_of_its_row_one_lane_of_eight() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = scope(
        &graph,
        &native.fabric,
        "site/rows[0]/row/leaf_racks[0]/rack/groups[0]/group/leaves[2]/leaf",
    );
    let nodes = DEFAULT.racks * DEFAULT.nodes;
    assert_eq!(lost.node.len(), nodes);
    assert!(per_node(&lost).values().all(|n| *n == 1));
    assert_eq!(per_node(&lost).len(), nodes);
    assert_eq!(lost.up.len(), D * 4);
    assert!(lost.up.iter().all(|l| l.row == 0 && l.plane == 2));
}

#[test]
fn one_leaf_rack_takes_every_lane_of_its_nics_from_the_row() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = scope(
        &graph,
        &native.fabric,
        "site/rows[1]/row/leaf_racks[0]/rack",
    );
    let nodes = DEFAULT.racks * DEFAULT.nodes;
    // NICS = 1: one leaf rack holds all 8 planes: every node loses all 8 lanes of its one NIC.
    assert_eq!(lost.node.len(), nodes * 8);
    assert!(per_node(&lost).values().all(|n| *n == 8));
    assert_eq!(lost.up.len(), DEFAULT.planes() * D * 4);
    assert!(lost.node.iter().all(|l| l.row == 1));
}

#[test]
fn one_row_end_part_fails_four_uplink_lanes_per_leaf_of_the_pair() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    // idx = P U + t = 1*3 + 2 = 5: plane 1, up face 2, tray 0 slot 5.
    let lost = scope(
        &graph,
        &native.fabric,
        "site/pairs[0]/eor/trays[0]/tray/slots[5]/part",
    );
    assert_eq!(lost.up.len(), 8);
    assert!(lost.node.is_empty());
    assert_eq!(
        per_leaf_up(&lost),
        BTreeMap::from([((0, 1), 4), ((1, 1), 4)])
    );
    assert!(lost.up.iter().all(|l| l.plane == 1 && l.face == 2));
}

#[test]
fn one_row_end_tray_fails_its_parts_by_the_planes_they_serve() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let parts = DEFAULT.planes() * D;
    for x in 0..parts.div_ceil(8) {
        let lost = scope(
            &graph,
            &native.fabric,
            &format!("site/pairs[0]/eor/trays[{x}]/tray"),
        );
        let populated = (parts - 8 * x).min(8);
        assert_eq!(lost.up.len(), populated * 8, "tray {x}");
        let mut want: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for idx in 8 * x..8 * x + populated {
            for row in 0..2 {
                *want.entry((row, idx / D)).or_default() += 4;
            }
        }
        assert_eq!(per_leaf_up(&lost), want, "tray {x}");
        assert!(lost.node.is_empty());
    }
}

#[test]
fn one_spine_trunk_fails_two_lanes_from_each_leaf_of_the_pair() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    // Part 5 (plane 1, face 2), out face 1: trunk T = 2*2 + 1 = 5.
    let lost = scope(
        &graph,
        &native.fabric,
        "site/pairs[0]/eor/trays[0]/tray/slots[5]/trunks[1]/trunk",
    );
    assert_eq!(lost.up.len(), 4);
    assert_eq!(
        per_leaf_up(&lost),
        BTreeMap::from([((0, 1), 2), ((1, 1), 2)])
    );
    assert!(lost.up.iter().all(|l| l.hall == 5 % 4 && l.spine == 5 / 4));
}

#[test]
fn one_spine_fails_its_trunks_lanes_and_one_spine_hall_costs_each_leaf_by_formula() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let spine = scope(
        &graph,
        &native.fabric,
        "site/halls[0]/hall/planes[3]/rack/spines[1]/spine",
    );
    assert_eq!(spine.up.len(), 4);
    assert_eq!(
        per_leaf_up(&spine),
        BTreeMap::from([((0, 3), 2), ((1, 3), 2)])
    );
    assert!(spine
        .up
        .iter()
        .all(|l| l.hall == 0 && l.spine == 1 && l.plane == 3));
    for h in 0..DEFAULT.halls {
        let lost = scope(&graph, &native.fabric, &format!("site/halls[{h}]/hall"));
        // Each leaf loses two lanes per spine of its plane in the hall.
        assert_eq!(
            lost.up.len(),
            2 * DEFAULT.rows * DEFAULT.planes() * DEFAULT.spines_in(h) * 2 / 2
        );
        assert!(
            per_leaf_up(&lost)
                .values()
                .all(|n| *n == 2 * DEFAULT.spines_in(h)),
            "hall {h}"
        );
        assert_eq!(per_leaf_up(&lost).len(), DEFAULT.rows * DEFAULT.planes());
    }
}

#[test]
fn a_frame_patch_cable_fails_the_lanes_of_its_trunk() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = scope(
        &graph,
        &native.fabric,
        "site/halls[1]/hall/planes[0]/rack/spines[0]/faces[0]/patch",
    );
    assert_eq!(lost.up.len(), 4);
    assert!(lost
        .up
        .iter()
        .all(|l| l.hall == 1 && l.spine == 0 && l.plane == 0));
}

// ---- Whole-design materialize ----

#[test]
fn whole_design_materialize_places_trays_and_the_leaf_rack_budget_by_formula() {
    let native = compile_example();
    let view = fabric_engine::materialization::materialize(
        &native.fabric,
        fabric_model::MaterializeDefaults::default(),
    )
    .unwrap();
    let reloaded: fabric_model::materialized::MaterializedView =
        serde_json::from_value(serde_json::to_value(&view).unwrap()).unwrap();
    fabric_model::materialized::validate_materialized_identities(&reloaded).unwrap();
    fabric_model::materialized::validate_materialized_rack_placements(&reloaded).unwrap();
    let trays: BTreeMap<_, _> = view
        .rack_equipment
        .iter()
        .filter(|item| item.role == fabric_model::RackEquipmentRole::ModuleTray)
        .map(|item| (item.path.as_str(), item))
        .collect();
    // Panels: one per group (two groups per leaf rack, one panel per two node racks), 2U with 9
    // positions; row end: ceil(PLANES * U / 8) trays of 1U with 8 positions per pair.
    let pairs = DEFAULT.pairs();
    let eor = (DEFAULT.planes() * D).div_ceil(8);
    let panels = DEFAULT.rows * DEFAULT.nics * 2 * (DEFAULT.racks / 2);
    assert_eq!(trays.len(), panels + pairs * eor);
    let pad = DEFAULT.racks / 2; // panels per group
    for row in 0..DEFAULT.rows {
        for g in 0..2 {
            for j in 0..pad {
                let path = format!(
                    "site/rows[{row}]/row/leaf_racks[0]/rack/groups[{g}]/group/panels[{j}]/tray"
                );
                let tray = trays[path.as_str()];
                assert_eq!(
                    (tray.height_u, tray.module_positions),
                    (2, Some(9)),
                    "{path}"
                );
                // A group stands from U 1 + g (2 PAIRS + 8): its panels at 2 each.
                let start = 1 + g as u32 * (2 * pad as u32 + 8) + 2 * j as u32;
                assert_eq!(view.device_rack_placements[&path].start_u, start, "{path}");
            }
        }
    }
    for w in 0..pairs {
        for x in 0..eor {
            let path = format!("site/pairs[{w}]/eor/trays[{x}]/tray");
            let tray = trays[path.as_str()];
            assert_eq!(
                (tray.height_u, tray.module_positions),
                (1, Some(8)),
                "{path}"
            );
            assert_eq!(
                view.device_rack_placements[&path].start_u,
                1 + x as u32,
                "{path}"
            );
        }
    }
    // The leaf rack's budget: PAIRS panels of 2U and 4 leaves of 2U per group, two groups:
    // 2 (2 PAIRS + 8) units of 48.
    let used = 2 * (2 * pad + 8);
    println!("leaf rack uses {used} of 48 rack units");
    let in_rack: u32 = view
        .device_rack_placements
        .iter()
        .filter(|(path, _)| path.starts_with("site/rows[0]/row/leaf_racks[0]/rack/"))
        .map(|(_, placement)| placement.height_u)
        .sum();
    assert_eq!(in_rack as usize, used);
    assert!(used <= 48);
    // Every module is in a tray: no panel has a height of its own except the frames.
    for panel in &view.panels {
        if panel.id.contains("/faces") || panel.id.contains("/frame") {
            continue;
        }
        assert!(
            panel.height_u.is_none() && panel.tray.is_some(),
            "{}",
            panel.id
        );
    }
}

#[test]
fn the_36_connector_panel_is_a_full_nine_module_tray_and_the_rack_budget_holds() {
    // RACKS = 2, NODES = 18: the GB200 rack, 36 rear positions, 9 modules in one 2U tray; a leaf
    // has 9 down and 9 up faces (odd); the leaf rack needs 2 (2 + 8) = 20 units.
    let dim = Dim {
        nodes: 18,
        ..DEFAULT
    };
    let native = compile_dim(dim);
    assert_eq!(dim.d(), 9);
    let found = node_lanes(&native.fabric);
    assert_eq!(found, expected_node_lanes(dim));
    let view = fabric_engine::materialization::materialize(
        &native.fabric,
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
    // One more module than the tray holds is refused by name.
    let dir = variant(
        Dim {
            nodes: 20,
            ..DEFAULT
        },
        |d| d,
        |c| c,
        |_| {},
    );
    assert!(
        error_of(&dir).contains("panel_tray_holds_at_most_9_modules")
            || error_of(&dir).contains("tray")
    );
}

// ---- Port templates (RT-ARCH-814 step 4b.3i-templates) ----
//
// The leaf, spine and computer specifications are terminal templates whose port counts follow the
// design: a leaf has D down and D up faces packed two to a cage (down faces first), so it has
// `(D + D) / 2 = D` installed optics and 8 D terminals, with one cage holding the last down face and
// the first up face when D is odd; a computer has `NICS` optics.

/// The installed optics of each device whose path ends with `suffix`, by device path.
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

#[test]
fn a_leaf_has_one_optic_per_two_faces_and_the_odd_face_shares_a_cage() {
    // D = 3: 3 + 3 faces, 3 cages: down 0 and 1, down 2 with up 0, up 1 and 2. The fixed 10 + 10
    // specification had 10 optics and 80 terminals per leaf; this one has 3 and 24.
    let native = compile_example();
    let leaves = optics_by_device(&native.fabric, "/leaf");
    assert_eq!(leaves.len(), DEFAULT.rows * DEFAULT.planes());
    for (leaf, optics) in &leaves {
        assert_eq!(optics.len(), DEFAULT.d(), "{leaf}");
        let mixed = optics
            .iter()
            .find(|o| o.id == format!("{leaf}/xcvr1"))
            .unwrap();
        assert_eq!(
            mixed.connector_ids,
            [format!("{leaf}/d2_0"), format!("{leaf}/u0_0")]
        );
        assert_eq!(mixed.port_label.as_deref(), Some("2"));
    }
    for (node, optics) in &optics_by_device(&native.fabric, "/node") {
        assert_eq!(optics.len(), DEFAULT.nics, "{node}");
    }
}

#[test]
fn the_closed_forms_hold_where_the_fixed_leaf_could_not_serve() {
    // 18 faces each way (RACKS 4, NODES 18) and 15 each way (RACKS 6, NODES 10, odd: the cage
    // `(D - 1) / 2` holds down face 14 and up face 0); the fixed specification stopped at 10.
    // A computer with two NICs has two optics, and every NIC is in a connection.
    for dim in [
        Dim {
            racks: 4,
            nodes: 18,
            ..DEFAULT
        },
        Dim {
            racks: 6,
            nodes: 10,
            nics: 2,
            ..DEFAULT
        },
    ] {
        let native = compile_dim(dim);
        assert_eq!(
            node_lanes(&native.fabric),
            expected_node_lanes(dim),
            "{dim:?}"
        );
        assert_eq!(up_lanes(&native.fabric), expected_up_lanes(dim), "{dim:?}");
        let leaves = optics_by_device(&native.fabric, "/leaf");
        assert_eq!(leaves.len(), dim.rows * dim.planes());
        for (leaf, optics) in &leaves {
            assert_eq!(optics.len(), dim.d(), "{dim:?} {leaf}");
            if dim.d() % 2 == 1 {
                let mixed = optics
                    .iter()
                    .find(|o| o.id == format!("{leaf}/xcvr{}", (dim.d() - 1) / 2))
                    .unwrap();
                assert_eq!(
                    mixed.connector_ids,
                    [format!("{leaf}/d{}_0", dim.d() - 1), format!("{leaf}/u0_0")]
                );
            }
        }
        for (node, optics) in &optics_by_device(&native.fabric, "/node") {
            assert_eq!(optics.len(), dim.nics, "{dim:?} {node}");
        }
    }
}
