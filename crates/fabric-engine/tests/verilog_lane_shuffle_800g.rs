#![cfg(feature = "verilog")]
//! The 800G lane shuffle fabric (RT-ARCH-814 step 4b.3h-vocab), verified by analysis: the wiring of
//! `examples/designs/lane-shuffle-800g` is a closed form of its dimensions, and the product's lane
//! links, checks and failure sets must equal it. No saved expansion is read. The design is the
//! 8-lane sibling of `lane-shuffle-two-stage` (which it leaves alone).
//!
//! Dimensions: one octet of eight leaves (leaf l is front face l of every end-of-row part),
//! UPLINKS uplink ports of eight 100G lanes per leaf on one MPO-16 face, one 64-lane shuffle part
//! per uplink index u, eight trunks per part, two spine halls of SPINES = 4 * UPLINKS spines. Lane
//! y of leaf l's port u leaves on trunk j = (l + y) mod 8 at lane position l, goes to spine hall
//! j mod 2 through that hall's patch frame at position k = 4u + j div 2, and lands whole on the
//! port of spine k of the hall, on lane l of the port.
use fabric_model::{
    latency::{LatencyDomain, LatencyState},
    optical::{
        ConstraintMode, FiberGrade, FiberState, FiberType, LinkState, OpticalBudgets, OpticalClass,
        PolarityState,
    },
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const LEAVES: usize = 8;
const UPLINKS: usize = 2;
const HALLS: usize = 2;
const SPINES: usize = 4 * UPLINKS;
const LANES: usize = 8;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example() -> PathBuf {
    root().join("examples/designs/lane-shuffle-800g")
}

const SPEC: &str = "specifications/configured/lane-shuffle-800g.json";

fn spec_value() -> Value {
    serde_json::from_str(&fs::read_to_string(root().join(SPEC)).unwrap()).unwrap()
}

#[derive(Debug)]
struct Shuffle800gModel {
    fabric: fabric_model::FabricDef,
    optical_budgets: OpticalBudgets,
    latency_bounds: fabric_model::latency::LatencyBounds,
    link_configurations:
        std::collections::BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable>,
}

fn placed_cable_configs(
    stored: &fabric_engine::model_store::StoredModel,
) -> std::collections::BTreeMap<String, fabric_engine::verilog_constraints::ConfiguredCable> {
    use fabric_model::normalized::{RowKey, Table};
    let mut out = std::collections::BTreeMap::new();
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

fn compile_with(design: &Path, mode: ConstraintMode) -> anyhow::Result<Shuffle800gModel> {
    use fabric_engine::model_store::physical;
    let archive = tempfile::tempdir()?;
    physical::build_archive(design, archive.path(), mode, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let link_configurations = placed_cable_configs(&stored);
    Ok(Shuffle800gModel {
        fabric: stored.fabric()?,
        optical_budgets: stored.optical_budgets()?,
        latency_bounds: stored
            .latency_bounds()?
            .unwrap_or_else(|| fabric_model::latency::LatencyBounds::none(mode)),
        link_configurations,
    })
}

fn compile(design: &Path) -> anyhow::Result<Shuffle800gModel> {
    compile_with(design, ConstraintMode::Strict)
}

fn compile_example() -> Shuffle800gModel {
    compile(&example().join("design.v")).unwrap()
}

/// The trunk index of lane `y` of leaf `l`.
fn trunk_of(l: usize, y: usize) -> usize {
    (l + y) % LANES
}

/// One lane link of a leaf uplink port, read from the lowered connections.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Lane {
    leaf: usize,
    uplink: usize,
    lane: usize,
    hall: usize,
    spine: usize,
    /// The spine port (there is one) and the lane of it.
    port: usize,
    port_lane: usize,
    cables: BTreeSet<String>,
}

/// The first number between `key` and the next `]` after it in `path`.
fn index_after(path: &str, key: &str) -> usize {
    let at = path.find(key).unwrap_or_else(|| panic!("{key} in {path}")) + key.len();
    let end = path[at..].find(']').unwrap();
    path[at..at + end].parse().unwrap()
}

fn lanes(fabric: &fabric_model::FabricDef) -> Vec<Lane> {
    let mut result = Vec::new();
    for c in &fabric.connections {
        let (spine, leaf) = if c.src_path.contains("/spine/p") {
            (&c.src_path, &c.dst_path)
        } else if c.dst_path.contains("/spine/p") {
            (&c.dst_path, &c.src_path)
        } else {
            continue;
        };
        let terminal = leaf.rsplit('/').next().unwrap(); // u<port>_<lane>
        let (uplink, lane) = terminal[1..].split_once('_').unwrap();
        let port = spine.rsplit("/p").next().unwrap(); // <port>_<lane>
        let (port, port_lane) = port.split_once('_').unwrap();
        result.push(Lane {
            leaf: index_after(leaf, "leaves["),
            uplink: uplink.parse().unwrap(),
            lane: lane.parse().unwrap(),
            hall: index_after(spine, "halls["),
            spine: index_after(spine, "spines["),
            port: port.parse().unwrap(),
            port_lane: port_lane.parse().unwrap(),
            cables: c.segment_cable_ids.iter().cloned().collect(),
        });
    }
    result.sort();
    result
}

/// The closed form: every lane of every uplink port of every leaf.
fn expected() -> Vec<Lane> {
    let mut result = Vec::new();
    for l in 0..LEAVES {
        for u in 0..UPLINKS {
            for y in 0..LANES {
                let j = trunk_of(l, y);
                let (hall, spine) = (j % 2, 4 * u + j / 2);
                let cables = [
                    format!("plane/eor/slots[{u}]/patches[{l}]/patch"),
                    format!("plane/eor/slots[{u}]/trunks[{j}]/trunk"),
                    format!("plane/frames[{hall}]/positions[{spine}]/patch"),
                ];
                result.push(Lane {
                    leaf: l,
                    uplink: u,
                    lane: y,
                    hall,
                    spine,
                    port: 0,
                    port_lane: l,
                    cables: cables.into_iter().collect(),
                });
            }
        }
    }
    result.sort();
    result
}

#[test]
fn every_lane_link_equals_the_closed_form() {
    let native = compile_example();
    let found = lanes(&native.fabric);
    assert_eq!(found.len(), LEAVES * UPLINKS * LANES);
    assert_eq!(found, expected());
}

/// The lane links composed from the cable segments and passive wiring of the term track equal
/// the closed form above.
#[test]
fn the_composed_lane_links_equal_the_closed_form() {
    let design = example().join("design.v");
    let project = fabric_verilog::project::Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = fabric_verilog::elaborate::Elaborator::default()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let cx = fabric_engine::build::BuildCx::new(&blocks, &registry).unwrap();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let expanded = fabric_engine::build::expand::expand_rows(&model).unwrap();
    let found = lanes(&expanded);
    assert_eq!(found.len(), LEAVES * UPLINKS * LANES);
    assert_eq!(found, expected());
    let native = compile_example();
    assert_eq!(expanded.connections.len(), native.fabric.connections.len());
    assert_eq!(expanded.connectors.len(), native.fabric.connectors.len());
}

#[test]
fn every_leaf_reaches_every_spine_with_exactly_one_lane() {
    let found = lanes(&compile_example().fabric);
    for leaf in 0..LEAVES {
        let reached: Vec<_> = found
            .iter()
            .filter(|l| l.leaf == leaf)
            .map(|l| (l.hall, l.spine))
            .collect();
        let distinct: BTreeSet<_> = reached.iter().copied().collect();
        assert_eq!(
            reached.len(),
            UPLINKS * LANES,
            "leaf {leaf} has every lane linked"
        );
        assert_eq!(
            distinct.len(),
            HALLS * SPINES,
            "leaf {leaf} reaches each of the 16 spines once"
        );
    }
}

#[test]
fn the_eight_lanes_of_one_port_end_on_eight_different_spines() {
    let found = lanes(&compile_example().fabric);
    for leaf in 0..LEAVES {
        for uplink in 0..UPLINKS {
            let spines: BTreeSet<_> = found
                .iter()
                .filter(|l| l.leaf == leaf && l.uplink == uplink)
                .map(|l| (l.hall, l.spine))
                .collect();
            assert_eq!(spines.len(), LANES, "leaf {leaf} port {uplink}");
        }
    }
}

#[test]
fn a_trunk_carries_eight_leaves_onto_one_spine_port_lane_for_lane() {
    let found = lanes(&compile_example().fabric);
    let mut trunks: BTreeMap<String, Vec<&Lane>> = BTreeMap::new();
    for lane in &found {
        let trunk = lane.cables.iter().find(|c| c.ends_with("/trunk")).unwrap();
        trunks.entry(trunk.clone()).or_default().push(lane);
    }
    assert_eq!(trunks.len(), UPLINKS * LANES, "16 trunks");
    for (trunk, carried) in &trunks {
        assert_eq!(carried.len(), LANES, "{trunk}");
        let leaves: BTreeSet<_> = carried.iter().map(|l| l.leaf).collect();
        assert_eq!(leaves.len(), LEAVES, "{trunk}: eight different leaves");
        let spines: BTreeSet<_> = carried.iter().map(|l| (l.hall, l.spine, l.port)).collect();
        assert_eq!(spines.len(), 1, "{trunk}: whole on one spine port");
        // Lane i of the trunk is on lane i of the port: the lane position of leaf i is i.
        assert!(
            carried.iter().all(|l| l.port_lane == l.leaf),
            "{trunk}: lane i on lane i"
        );
    }
}

#[test]
fn every_spine_port_holds_one_lane_from_each_of_the_eight_leaves() {
    let found = lanes(&compile_example().fabric);
    let mut by_spine: BTreeMap<(usize, usize), Vec<&Lane>> = BTreeMap::new();
    for lane in &found {
        by_spine
            .entry((lane.hall, lane.spine))
            .or_default()
            .push(lane);
    }
    assert_eq!(by_spine.len(), HALLS * SPINES);
    for (spine, carried) in &by_spine {
        assert_eq!(carried.len(), LANES, "{spine:?}");
        let leaves: BTreeSet<_> = carried.iter().map(|l| l.leaf).collect();
        assert_eq!(leaves.len(), LEAVES, "{spine:?}: one lane from every leaf");
        let port_lanes: BTreeSet<_> = carried.iter().map(|l| (l.port, l.port_lane)).collect();
        assert_eq!(
            port_lanes.len(),
            LANES,
            "{spine:?}: eight distinct lanes of one port"
        );
    }
}

#[test]
fn spines_have_one_lane_granular_800g_port_of_eight_lanes() {
    let native = compile_example();
    let spines: Vec<_> = native
        .fabric
        .switches
        .iter()
        .filter(|s| s.tier == "spine")
        .collect();
    assert_eq!(spines.len(), HALLS * SPINES);
    assert!(spines.iter().all(|s| s.num_ports as usize == LANES));
}

// ---- Optics, link rates and the mixed-port rule ----

#[test]
fn every_lane_link_is_100g_the_ports_are_800g_and_the_downlinks_are_whole_links() {
    let native = compile_example();
    for lane in expected() {
        for cable in &lane.cables {
            let link = &native.link_configurations[cable];
            assert_eq!(link.rate_bps, Some(100_000_000_000), "{cable}");
        }
    }
    let on = |device: &'static str| {
        native
            .fabric
            .transceivers
            .iter()
            .filter(move |t| {
                t.device_path
                    .as_deref()
                    .is_some_and(|d| d.ends_with(device))
            })
            .collect::<Vec<_>>()
    };
    // The leaf: two lane-granular uplink optics and two link-granular downlink optics, every one
    // an 800G OSFP on one MPO-16 face; the spine: one lane-granular port; the computer: one
    // link-granular NIC.
    let (leaf, spine, node) = (on("/leaf"), on("/spine"), on("/node"));
    assert_eq!(leaf.len(), LEAVES * (UPLINKS + 2));
    assert_eq!(spine.len(), HALLS * SPINES);
    assert_eq!(node.len(), LEAVES * 2);
    for optic in leaf.iter().chain(&spine).chain(&node) {
        assert_eq!(
            optic.capacity_bps, 800_000_000_000,
            "{:?}",
            optic.device_path
        );
        assert_eq!(optic.connector_types, vec!["Mpo16"]);
        assert_eq!(optic.catalog_ref.as_deref(), Some("osfp_800g_1xmpo16"));
    }
    // Lane-granular optics name their eight lane terminals on the one face.
    let lane_granular: Vec<_> = leaf
        .iter()
        .chain(&spine)
        .filter(|t| {
            t.connector_lane_ports
                .first()
                .is_some_and(|ports| ports.len() == LANES)
        })
        .collect();
    assert_eq!(lane_granular.len(), LEAVES * UPLINKS + HALLS * SPINES);
    // The downlinks stay link granular 800G: one 800G fiber per computer.
    let fibers: Vec<_> = native
        .link_configurations
        .iter()
        .filter(|(name, _)| name.contains("/hosts["))
        .collect();
    assert_eq!(fibers.len(), LEAVES * 2);
    assert!(fibers
        .iter()
        .all(|(_, link)| link.rate_bps == Some(800_000_000_000)));
}

// ---- The 8 x 8 shuffle part and the adapter frame ----

/// The mapping by formula: lane y of front face i is back face (i + y) mod 8 at lane i.
fn mapping() -> Vec<u32> {
    (0..LANES * LANES)
        .map(|k| {
            let (i, y) = (k / LANES, k % LANES);
            (((i + y) % LANES) * LANES + i) as u32
        })
        .collect()
}

#[test]
fn the_shuffle_part_is_one_fixed_8_lane_wiring_and_the_frame_is_straight_through() {
    let native = compile_example();
    let shuffles: Vec<_> = native
        .fabric
        .panels
        .iter()
        .filter(|p| p.panel_type == "lane-shuffle-800g.shuffle.v1")
        .collect();
    assert_eq!(shuffles.len(), UPLINKS);
    for panel in &shuffles {
        assert_eq!(
            panel.part.as_ref().map(|p| p.part_number.as_str()),
            Some("CONFIGURED-LANE-SHUFFLE-8X8")
        );
        assert_eq!(
            panel.wiring,
            Some(fabric_model::schema::WiringPattern::Structured(
                fabric_model::schema::WiringPatternStructured::LaneShuffle {
                    lanes: 8,
                    mapping: mapping()
                }
            ))
        );
        // Each back face holds one lane from each front face.
        for back in 0..LANES as u32 {
            let fronts: BTreeSet<_> = mapping()
                .iter()
                .enumerate()
                .filter(|(_, b)| **b / LANES as u32 == back)
                .map(|(f, _)| f / LANES)
                .collect();
            assert_eq!(fronts.len(), LEAVES, "back face {back}");
        }
    }
    // One frame per spine hall, a straight-through adapter of one mated pair.
    let frames: Vec<_> = native
        .fabric
        .panels
        .iter()
        .filter(|p| p.panel_type == "lane-shuffle-800g.frame.v1")
        .collect();
    assert_eq!(frames.len(), HALLS);
    for frame in frames {
        assert_eq!(
            frame.wiring,
            Some(fabric_model::schema::WiringPattern::Named(
                fabric_model::schema::WiringPatternName::StraightThrough
            )),
            "{}",
            frame.id
        );
    }
}

// ---- Checks: hop bound, bandwidth, dangling ends, specification errors ----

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

/// The example in a temporary directory with its design text, constraints, specification and
/// manifest rewritten.
fn mutated_all(
    design: impl Fn(String) -> String,
    constraints: impl Fn(String) -> String,
    spec: impl Fn(&mut Value),
    manifest: impl Fn(&mut Value),
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_dir(&example(), temp.path());
    let text = fs::read_to_string(temp.path().join("design.v")).unwrap();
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
    let mut value: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join("design.json")).unwrap())
            .unwrap();
    value["specifications"] = json!(["spec.json"]);
    manifest(&mut value);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    temp
}

fn mutated_with(
    design: impl Fn(String) -> String,
    constraints: impl Fn(String) -> String,
    spec: impl Fn(&mut Value),
) -> tempfile::TempDir {
    mutated_all(design, constraints, spec, |_| {})
}

fn mutated(
    design: impl Fn(String) -> String,
    constraints: impl Fn(String) -> String,
) -> tempfile::TempDir {
    mutated_with(design, constraints, |_| {})
}

fn with_spec(spec: impl Fn(&mut Value)) -> tempfile::TempDir {
    mutated_with(|d| d, |c| c, spec)
}

fn compile_in(dir: &tempfile::TempDir, mode: ConstraintMode) -> anyhow::Result<Shuffle800gModel> {
    compile_with(&dir.path().join("design.v"), mode)
}

fn error_of(temp: &tempfile::TempDir) -> String {
    format!("{:#}", compile(&temp.path().join("design.v")).unwrap_err())
}

/// The component of the specification whose id is `lane-shuffle-800g.<name>.v1`.
fn component<'a>(spec: &'a mut Value, name: &str) -> &'a mut Value {
    let id = format!("lane-shuffle-800g.{name}.v1");
    spec["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("component {id}"))
}

fn mode_of<'a>(spec: &'a mut Value, name: &str, mode: &str) -> &'a mut Value {
    component(spec, name)["modes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|m| m["id"] == mode)
        .unwrap()
}

#[test]
fn a_lane_link_counts_as_one_link_in_the_hop_bound() {
    // NIC, leaf, spine, leaf, NIC: four links (a lane link through two panels and three cables
    // is one) and three forwarding devices of two internal hops each.
    compile_example();
    let tight = mutated(
        |d| d,
        |c| c.replace("RT_MAX_HOP_COUNT 10", "RT_MAX_HOP_COUNT 9"),
    );
    let error = error_of(&tight);
    assert!(
        error.contains("is 10 graph-edge hops, exceeding 9"),
        "{error}"
    );
}

#[test]
fn bandwidth_is_exactly_one_to_one_and_a_missing_lane_breaks_it() {
    // 1600G of downlinks against 16 x 100G of lanes is exactly 1:1; leaving one lane out of the
    // uplink set makes it 16:15, which {1 1} refuses.
    let short = mutated(
        |d| d,
        |c| c.replace("for {set k 0} {$k<16}", "for {set k 0} {$k<15}"),
    );
    let error = error_of(&short);
    assert!(
        error.contains("exceed aggregate bandwidth bounds"),
        "{error}"
    );
}

#[test]
fn a_lane_left_unconnected_is_a_dangling_end() {
    // The last spine of each hall is left out: the eight lanes of its patch cable dangle.
    let dropped = mutated(
        |d| {
            d.replace(
                "for(s=0;s<SPINES;s=s+1) begin:spines",
                "for(s=0;s<SPINES-1;s=s+1) begin:spines",
            )
        },
        |c| c,
    );
    let error = error_of(&dropped);
    assert!(
        error.contains("requires exactly one physical endpoint, got 0"),
        "{error}"
    );
}

#[test]
fn the_shuffle_wiring_must_stay_a_bijection() {
    let broken = with_spec(|spec| {
        component(spec, "shuffle")["panel"]["wiring"]["mapping"][1] = json!(0);
    });
    let error = error_of(&broken);
    assert!(error.contains("complete in-range bijection"), "{error}");
}

// ---- Failure analysis ----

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

/// The lane links a set of failed cables takes down.
fn lost_by_cables(graph: &Graph, fabric: &fabric_model::FabricDef, cables: &[String]) -> Vec<Lane> {
    let mut failed = fabric_graph::FailureSet::new();
    for cable in cables {
        failed.merge(&graph.graph.fail_cable_by_name(cable).unwrap());
    }
    lost_by_failure(graph, fabric, &failed)
}

/// The failure unit at `paths` (their union), by the scope entry point.
fn scope(
    graph: &Graph,
    fabric: &fabric_model::FabricDef,
    paths: &[&str],
) -> fabric_graph::ScopeFailure {
    let mut union: Option<fabric_graph::ScopeFailure> = None;
    for path in paths {
        let unit = graph.graph.fail_scope(Some(fabric), path).unwrap();
        match union.as_mut() {
            None => union = Some(unit),
            Some(all) => {
                all.failure.merge(&unit.failure);
                all.devices += unit.devices;
                all.passive_parts += unit.passive_parts;
                all.cables.extend(unit.cables);
            }
        }
    }
    union.unwrap()
}

/// The lane links a failure set takes down: a lane is lost when a failed edge or a failed vertex
/// is on its path from the leaf port to the spine port.
fn lost_by_failure(
    graph: &Graph,
    fabric: &fabric_model::FabricDef,
    failure: &fabric_graph::FailureSet,
) -> Vec<Lane> {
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
    let all = lanes(fabric);
    let mut lost = Vec::new();
    for connection in &fabric.connections {
        if !connection.src_path.contains("/spine/p") && !connection.dst_path.contains("/spine/p") {
            continue;
        }
        let mut ends = [
            fabric_graph::VertexId::from_path(&connection.src_path),
            fabric_graph::VertexId::from_path(&connection.dst_path),
        ];
        ends.sort();
        if edges.contains(&ends)
            || vertex_failed(&connection.src_path)
            || vertex_failed(&connection.dst_path)
        {
            lost.extend(
                all.iter()
                    .filter(|l| l.cables == connection.segment_cable_ids.iter().cloned().collect())
                    .cloned(),
            );
        }
    }
    lost.sort();
    lost
}

fn per_leaf(lost: &[Lane]) -> BTreeMap<usize, usize> {
    lost.iter().fold(BTreeMap::new(), |mut acc, l| {
        *acc.entry(l.leaf).or_default() += 1;
        acc
    })
}

fn each_leaf(count: usize) -> BTreeMap<usize, usize> {
    (0..LEAVES).map(|l| (l, count)).collect()
}

#[test]
fn a_trunk_fails_eight_lanes_one_per_leaf() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    for u in 0..UPLINKS {
        for j in 0..LANES {
            let lost = lost_by_cables(
                &graph,
                &native.fabric,
                &[format!("plane/eor/slots[{u}]/trunks[{j}]/trunk")],
            );
            assert_eq!(lost.len(), LANES, "trunk {u}/{j}");
            assert_eq!(per_leaf(&lost), each_leaf(1));
            assert!(lost.iter().all(|l| l.uplink == u));
            // One spine port: the trunk lands whole.
            let ends: BTreeSet<_> = lost.iter().map(|l| (l.hall, l.spine)).collect();
            assert_eq!(ends.len(), 1);
        }
    }
}

#[test]
fn a_shuffle_part_fails_sixty_four_lanes_eight_per_leaf() {
    // The 64-lane part has no vertex: the scope at its path fails the sixteen cables on its
    // faces, the same set a hand-built union of them gives.
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    for u in 0..UPLINKS {
        let unit = scope(
            &graph,
            &native.fabric,
            &[&format!("plane/eor/slots[{u}]/part")],
        );
        assert_eq!(
            (unit.devices, unit.passive_parts, unit.cables.len()),
            (0, 1, 2 * LANES)
        );
        let lost = lost_by_failure(&graph, &native.fabric, &unit.failure);
        assert_eq!(lost.len(), LANES * LANES, "part {u}");
        assert_eq!(per_leaf(&lost), each_leaf(LANES));
        assert!(lost.iter().all(|l| l.uplink == u));
        let mut cables: Vec<String> = (0..LEAVES)
            .map(|l| format!("plane/eor/slots[{u}]/patches[{l}]/patch"))
            .collect();
        cables.extend((0..LANES).map(|j| format!("plane/eor/slots[{u}]/trunks[{j}]/trunk")));
        assert_eq!(unit.cables, cables.iter().cloned().collect());
        let mut by_hand = fabric_graph::FailureSet::new();
        for cable in &cables {
            by_hand.merge(&graph.graph.fail_cable_by_name(cable).unwrap());
        }
        assert_eq!(unit.failure.edges, by_hand.edges);
        assert!(unit.failure.vertices.is_empty());
        assert_eq!(lost, lost_by_cables(&graph, &native.fabric, &cables));
    }
}

#[test]
fn a_patch_cable_fails_the_eight_lanes_of_one_leaf_port() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = lost_by_cables(
        &graph,
        &native.fabric,
        &["plane/eor/slots[1]/patches[2]/patch".to_owned()],
    );
    assert_eq!(lost.len(), LANES);
    assert!(lost.iter().all(|l| l.leaf == 2 && l.uplink == 1));
}

#[test]
fn the_tray_fails_both_parts_and_with_them_every_lane_of_the_stage() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let analyzer = fabric_analysis::failure::FailureSimulator::new(&graph.graph).unwrap();
    // The tray at its path: both parts and their 32 cables; every leaf port is cut, so the
    // leaves lose each other.
    let tray = scope(&graph, &native.fabric, &["plane/eor"]);
    assert_eq!(
        (tray.devices, tray.passive_parts, tray.cables.len()),
        (0, UPLINKS, UPLINKS * 2 * LANES)
    );
    let lost = lost_by_failure(&graph, &native.fabric, &tray.failure);
    assert_eq!(lost.len(), LEAVES * UPLINKS * LANES);
    assert_eq!(per_leaf(&lost), each_leaf(UPLINKS * LANES));
    assert!(analyzer.analyze_failure(&tray.failure).lost_required_pairs > 0);
    // The same as the union of the two parts.
    let parts = scope(
        &graph,
        &native.fabric,
        &["plane/eor/slots[0]/part", "plane/eor/slots[1]/part"],
    );
    assert_eq!(parts.failure.edges, tray.failure.edges);
}

#[test]
fn a_frame_fails_its_hall_and_every_port_keeps_half_its_lanes() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let analyzer = fabric_analysis::failure::FailureSimulator::new(&graph.graph).unwrap();
    for hall in 0..HALLS {
        // The frame is passive with no vertex: its scope fails its 8 trunk ends and its 8
        // patches, which carry every lane to the hall.
        let unit = scope(
            &graph,
            &native.fabric,
            &[&format!("plane/frames[{hall}]/frame")],
        );
        assert_eq!(
            (unit.devices, unit.passive_parts, unit.cables.len()),
            (0, 1, 2 * SPINES)
        );
        let lost = lost_by_failure(&graph, &native.fabric, &unit.failure);
        assert_eq!(lost.len(), LEAVES * UPLINKS * LANES / 2);
        assert!(lost.iter().all(|l| l.hall == hall));
        for leaf in 0..LEAVES {
            for uplink in 0..UPLINKS {
                let gone = lost
                    .iter()
                    .filter(|l| l.leaf == leaf && l.uplink == uplink)
                    .count();
                assert_eq!(LANES - gone, LANES / 2, "leaf {leaf} port {uplink}");
            }
        }
        assert_eq!(
            analyzer.analyze_failure(&unit.failure).lost_required_pairs,
            0
        );
        // Both a patch cable of the frame and its trunk end fail one spine port.
        let patch = lost_by_cables(
            &graph,
            &native.fabric,
            &[format!("plane/frames[{hall}]/positions[3]/patch")],
        );
        assert_eq!(patch.len(), LANES);
        assert_eq!(per_leaf(&patch), each_leaf(1));
    }
}

#[test]
fn a_spine_and_a_spine_hall_fail_their_lane_links() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let found = lanes(&native.fabric);
    let analyzer = fabric_analysis::failure::FailureSimulator::new(&graph.graph).unwrap();
    // A spine is a device: every vertex it owns fails, and the lanes it terminates are one per
    // leaf; nothing else is lost.
    for (hall, spine) in [(1, 2), (0, 7)] {
        let device = format!("plane/halls[{hall}]/spines[{spine}]/spine");
        let node = graph
            .graph
            .hierarchy_node_by_path(&device)
            .unwrap()
            .unwrap();
        let vertices: Vec<_> = node.subtree_vertices().iter().map(|v| v.id()).collect();
        assert!(!vertices.is_empty());
        let by_vertex = graph.graph.fail_vertices(vertices);
        assert_eq!(analyzer.analyze_failure(&by_vertex).lost_required_pairs, 0);
        let unit = scope(&graph, &native.fabric, &[&device]);
        assert_eq!(
            (unit.devices, unit.passive_parts, unit.cables.len()),
            (1, 0, 0)
        );
        assert_eq!(unit.failure.vertices, by_vertex.vertices);
        assert_eq!(unit.failure.edges, by_vertex.edges);
        let lost = lost_by_failure(&graph, &native.fabric, &unit.failure);
        assert_eq!(lost.len(), LANES);
        assert_eq!(per_leaf(&lost), each_leaf(1));
        assert_eq!(
            lost,
            found
                .iter()
                .filter(|l| (l.hall, l.spine) == (hall, spine))
                .cloned()
                .collect::<Vec<_>>()
        );
    }
    // A spine hall: every leaf keeps half of its lanes and every uplink port 4 of 8.
    for hall in 0..HALLS {
        let lost: Vec<_> = found.iter().filter(|l| l.hall == hall).cloned().collect();
        assert_eq!(per_leaf(&lost), each_leaf(UPLINKS * LANES / 2));
        let unit = scope(&graph, &native.fabric, &[&format!("plane/halls[{hall}]")]);
        assert_eq!(
            (unit.devices, unit.passive_parts, unit.cables.len()),
            (SPINES, 0, 0)
        );
        let lost_by_scope = lost_by_failure(&graph, &native.fabric, &unit.failure);
        assert_eq!(lost_by_scope, lost);
        for leaf in 0..LEAVES {
            for uplink in 0..UPLINKS {
                let gone = lost_by_scope
                    .iter()
                    .filter(|l| l.leaf == leaf && l.uplink == uplink)
                    .count();
                assert_eq!(LANES - gone, LANES / 2, "leaf {leaf} uplink port {uplink}");
            }
        }
        assert_eq!(
            analyzer.analyze_failure(&unit.failure).lost_required_pairs,
            0,
            "no pair is lost with hall {hall}"
        );
    }
}

#[test]
fn a_cable_is_the_smallest_scope_and_a_missing_path_names_the_nearest() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let unit = scope(
        &graph,
        &native.fabric,
        &["plane/eor/slots[0]/trunks[1]/trunk"],
    );
    assert_eq!((unit.devices, unit.passive_parts), (0, 0));
    assert_eq!(unit.cables.len(), 1);
    let lost = lost_by_failure(&graph, &native.fabric, &unit.failure);
    assert_eq!(per_leaf(&lost), each_leaf(1));
    let error = graph
        .graph
        .fail_scope(Some(&native.fabric), "plane/eor/slots[7]/part")
        .unwrap_err()
        .to_string();
    assert!(error.contains("Nearest names"), "{error}");
    assert!(error.contains("'plane/eor/slots[0]'"), "{error}");
}

#[test]
fn each_lane_names_the_cables_and_panels_along_it() {
    let native = compile_example();
    let panels: BTreeSet<&str> = native.fabric.panels.iter().map(|p| p.id.as_str()).collect();
    for lane in expected() {
        // The panels a lane crosses are the panel faces its cables end on.
        let mut crossed = BTreeSet::new();
        for connector in &native.fabric.connectors {
            let Some(cable) = &connector.authored_cable_id else {
                continue;
            };
            if !lane.cables.contains(cable) {
                continue;
            }
            let port = connector.bind_port.as_deref().unwrap();
            if let Some((panel, _)) = port.rsplit_once('/') {
                if panels.contains(panel) {
                    crossed.insert(panel.to_owned());
                }
            }
        }
        let want: BTreeSet<String> = [
            format!("plane/eor/slots[{}]/part", lane.uplink),
            format!("plane/frames[{}]/frame", lane.hall),
        ]
        .into_iter()
        .collect();
        assert_eq!(crossed, want, "{lane:?}");
    }
}

// ---- The shuffle tray and the frames (RT-ARCH-814 step 4b.3g, 4b.3h-vocab) ----

fn edit_component(value: &mut Value, id: &str, edit: impl Fn(&mut Value)) {
    let component = value["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == id)
        .unwrap();
    edit(component);
}

#[test]
fn whole_fabric_materialize_places_the_tray_the_frames_and_the_parts_by_formula() {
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
    // One shuffle tray of 1U with 4 positions holds the two parts, at U1.
    let trays: Vec<_> = view
        .rack_equipment
        .iter()
        .filter(|item| item.role == fabric_model::RackEquipmentRole::ModuleTray)
        .collect();
    assert_eq!(trays.len(), 1);
    let tray = trays[0];
    assert_eq!(
        (
            tray.path.as_str(),
            tray.height_u,
            tray.module_positions,
            tray.rack_path.as_str()
        ),
        ("plane/eor", 1, Some(4), "plane")
    );
    assert_eq!(view.device_rack_placements["plane/eor"].start_u, 1);
    // The panels: the parts are modules of the tray (no height of their own), the frames are
    // mounted in the rack with a height and no tray.
    assert_eq!(view.panels.len(), UPLINKS + HALLS);
    let by_id: BTreeMap<&str, _> = view.panels.iter().map(|p| (p.id.as_str(), p)).collect();
    for u in 0..UPLINKS {
        let panel = by_id[format!("plane/eor/slots[{u}]/part").as_str()];
        assert!(panel.height_u.is_none(), "{}", panel.id);
        let at = panel.tray.as_ref().unwrap();
        assert_eq!((at.tray_id.as_str(), at.position), ("plane/eor", u as u32));
    }
    for hall in 0..HALLS {
        let panel = by_id[format!("plane/frames[{hall}]/frame").as_str()];
        assert_eq!(
            (panel.height_u, panel.tray.is_none()),
            (Some(1), true),
            "{}",
            panel.id
        );
        assert_eq!(
            view.device_rack_placements[&format!("plane/frames[{hall}]/frame")].start_u,
            2 + hall as u32
        );
    }
}

#[test]
fn a_tray_of_one_position_cannot_hold_the_two_parts() {
    let small = with_spec(|spec| {
        edit_component(spec, "lane-shuffle-800g.tray-1u4.v1", |c| {
            c["facts"]["module_positions"] = json!({"value": {"literal": 1}, "unit": "count"});
        })
    });
    let error = error_of(&small);
    assert!(
        error.contains("plane/eor holds at most 1 modules")
            && error.contains("slots[1]/part would be module 2"),
        "{error}"
    );
}

// ---- The optical loss budget (RT-ARCH-817) ----

/// The component's loss and length facts, read from the specification and never repeated.
fn literal(quantity: &Value) -> u64 {
    quantity["value"]["literal"].as_u64().unwrap()
}

/// `millimeters * 1e6 nm * attenuation mdB/km / 1e12 nm/km`, rounded up.
fn cable_loss(length_mm: u64, attenuation: u64) -> u64 {
    let product = u128::from(length_mm) * 1_000_000 * u128::from(attenuation);
    u64::try_from(product.div_ceil(1_000_000_000_000)).unwrap()
}

const PATCH_MM: u64 = 15_000;
const TRUNK_MM: u64 = 200_000;
const SPINE_PATCH_MM: u64 = 15_000;
const NIC_MM: u64 = 3_000;

fn find<'a>(spec: &'a Value, name: &str) -> &'a Value {
    let id = format!("lane-shuffle-800g.{name}.v1");
    spec["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("component {id}"))
}

fn pair_loss(spec: &Value, connector: &str) -> u64 {
    spec["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == connector)
        .unwrap()["mated_pair_loss"]["millidecibels"]
        .as_u64()
        .unwrap()
}

/// The loss of one passive crossing: every mated pair at the loss of the connector the faces
/// use (Mpo16 on every face here), plus the internal loss.
fn panel_loss(spec: &Value, name: &str) -> u64 {
    let panel = &find(spec, name)["panel"];
    panel["mated_pairs"].as_u64().unwrap() * pair_loss(spec, "Mpo16")
        + literal(&panel["internal_loss"])
}

struct Expected {
    loss: u64,
    length_nm: u64,
    budget: u64,
    reach_nm: u64,
}

fn expected_leaf_spine(spec: &Value) -> Expected {
    let lane = literal(&find(spec, "lane-cable")["cable"]["attenuation"]);
    let loss = cable_loss(PATCH_MM, lane)
        + panel_loss(spec, "shuffle")
        + cable_loss(TRUNK_MM, lane)
        + panel_loss(spec, "frame")
        + cable_loss(SPINE_PATCH_MM, lane);
    // The uplink and spine lanes are the eth100 modes.
    let mode = |name: &str| {
        find(spec, name)["modes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "eth100")
            .unwrap()
            .clone()
    };
    let (leaf, spine) = (mode("leaf"), mode("spine"));
    let smaller = |key: &str| literal(&leaf[key]).min(literal(&spine[key]));
    Expected {
        loss,
        length_nm: (PATCH_MM + TRUNK_MM + SPINE_PATCH_MM) * 1_000_000,
        budget: smaller("max_channel_insertion_loss"),
        reach_nm: smaller("reach") * 1_000_000,
    }
}

fn class_from<'a>(budgets: &'a OpticalBudgets, component: &str) -> &'a OpticalClass {
    let found: Vec<_> = budgets
        .classes
        .iter()
        .filter(|c| c.from.specification == format!("lane-shuffle-800g.{component}.v1"))
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one path class from {component}: {found:#?}"
    );
    found[0]
}

#[test]
fn the_128_lane_links_are_one_class_within_budget_equal_to_the_closed_formula() {
    let compiled = compile_example();
    let budgets = &compiled.optical_budgets;
    assert_eq!(budgets.constraints, ConstraintMode::Strict);
    let class = class_from(budgets, "leaf");
    let want = expected_leaf_spine(&spec_value());
    assert_eq!(class.links as usize, LEAVES * UPLINKS * LANES);
    assert_eq!(class.state, LinkState::WithinBudget);
    assert_eq!(class.loss_mdb, want.loss);
    assert_eq!(class.length_nm, want.length_nm);
    assert_eq!(class.budget_mdb, Some(want.budget));
    assert_eq!(class.reach_nm, Some(want.reach_nm));
    assert_eq!(
        class.margin_mdb,
        Some(want.budget as i64 - want.loss as i64)
    );
    assert_eq!(
        class.reach_margin_nm,
        Some(want.reach_nm as i64 - want.length_nm as i64)
    );
    assert!(class.unstated.is_empty(), "{:?}", class.unstated);
    assert_eq!(
        class.contributions.iter().map(|c| c.loss_mdb).sum::<u64>(),
        class.loss_mdb
    );
    // Five parts in the order of the lane: patch, shuffle, trunk, frame, patch.
    let path: Vec<_> = class
        .path
        .iter()
        .map(|s| s.specification.as_str())
        .collect();
    assert_eq!(
        path,
        [
            "lane-shuffle-800g.lane-cable.v1",
            "lane-shuffle-800g.shuffle.v1",
            "lane-shuffle-800g.lane-cable.v1",
            "lane-shuffle-800g.frame.v1",
            "lane-shuffle-800g.lane-cable.v1",
        ]
    );
    for step in [1, 3] {
        assert_eq!(class.path[step].front_connector.as_deref(), Some("Mpo16"));
        assert_eq!(class.path[step].back_connector.as_deref(), Some("Mpo16"));
    }
}

#[test]
fn the_whole_800g_computer_links_state_their_facts_and_are_within_budget() {
    let compiled = compile_example();
    let class = class_from(&compiled.optical_budgets, "computer");
    let spec = spec_value();
    let attenuation = literal(&find(&spec, "fiber")["cable"]["attenuation"]);
    assert_eq!(class.links as usize, LEAVES * 2);
    assert_eq!(class.state, LinkState::WithinBudget);
    assert_eq!(class.loss_mdb, cable_loss(NIC_MM, attenuation));
    assert_eq!(class.length_nm, NIC_MM * 1_000_000);
    assert_eq!(class.fiber, FiberState::Matched);
    assert_eq!(class.worst_grade, Some(FiberGrade::Os2));
    assert!(class.unstated.iter().all(|u| u.term != "attenuation"));
}

#[test]
fn removing_one_fact_turns_exactly_the_links_through_that_part_unknown() {
    type Remove = fn(&mut Value);
    let cases: Vec<(&str, Remove, &str, &str)> = vec![
        (
            "the shuffle part's internal loss",
            |s| {
                component(s, "shuffle")["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("internal_loss");
            },
            "lane-shuffle-800g.shuffle.v1",
            "internal_loss",
        ),
        (
            "the frame's mated pairs",
            |s| {
                component(s, "frame")["panel"]
                    .as_object_mut()
                    .unwrap()
                    .remove("mated_pairs");
            },
            "lane-shuffle-800g.frame.v1",
            "mated_pairs",
        ),
        (
            "the patch and trunk attenuation",
            |s| {
                component(s, "lane-cable")["cable"]
                    .as_object_mut()
                    .unwrap()
                    .remove("attenuation");
            },
            "lane-shuffle-800g.lane-cable.v1",
            "attenuation",
        ),
    ];
    for (what, remove, spec_id, term) in cases {
        let dir = with_spec(remove);
        let compiled = compile_in(&dir, ConstraintMode::Strict).unwrap();
        let class = class_from(&compiled.optical_budgets, "leaf");
        assert_eq!(class.state, LinkState::Unknown, "{what}");
        assert!(
            class
                .unstated
                .iter()
                .any(|u| u.component == spec_id && u.term == term),
            "{what}: {:?}",
            class.unstated
        );
        // The computer links do not cross it, except for the patch cable: they use the link cable.
        let nic = class_from(&compiled.optical_budgets, "computer");
        assert_eq!(nic.state, LinkState::WithinBudget, "{what}");
    }
    // The 800G link cable's attenuation turns only the computer links unknown.
    let dir = with_spec(|s| {
        component(s, "fiber")["cable"]
            .as_object_mut()
            .unwrap()
            .remove("attenuation");
    });
    let compiled = compile_in(&dir, ConstraintMode::Strict).unwrap();
    assert_eq!(
        class_from(&compiled.optical_budgets, "computer").state,
        LinkState::Unknown
    );
    assert_eq!(
        class_from(&compiled.optical_budgets, "leaf").state,
        LinkState::WithinBudget
    );
}

#[test]
fn a_trunk_past_the_reach_is_over_budget_with_the_exact_shortfall() {
    let trunk_mm = 500_000u64;
    let temp = mutated(
        |d| d.replace("LENGTH_MM(200000)", &format!("LENGTH_MM({trunk_mm})")),
        |c| c,
    );
    let want = expected_leaf_spine(&spec_value());
    let length_nm = (PATCH_MM + trunk_mm + SPINE_PATCH_MM) * 1_000_000;
    let compiled = compile_in(&temp, ConstraintMode::Warn).unwrap();
    let class = class_from(&compiled.optical_budgets, "leaf");
    assert_eq!(class.state, LinkState::OverBudget);
    assert_eq!(class.length_nm, length_nm);
    let shortfall = length_nm as i64 - want.reach_nm as i64;
    assert!(shortfall > 0);
    assert_eq!(class.reach_margin_nm, Some(-shortfall));
    // Loss is still within the budget: only the reach is exceeded.
    assert!(class.margin_mdb.unwrap() > 0);
    let message = class.over_budget_message();
    assert!(message.contains("exceeds the reach"), "{message}");
    assert!(
        message.contains(&format!(
            "by {}.{:03} m",
            shortfall / 1_000_000_000,
            (shortfall / 1_000_000) % 1000
        )),
        "{message}"
    );
    // Strict, the default, fails the build with that finding.
    let error = format!(
        "{:#}",
        compile_in(&temp, ConstraintMode::Strict).unwrap_err()
    );
    assert!(error.contains("is over budget"), "{error}");
}

// ---- Fiber type, grade and polarity (RT-ARCH-817) ----

#[test]
fn all_128_lane_links_have_the_right_fiber_and_the_right_polarity() {
    let compiled = compile_example();
    let budgets = &compiled.optical_budgets;
    let class = class_from(budgets, "leaf");
    assert_eq!(class.links as usize, LEAVES * UPLINKS * LANES);
    assert_eq!(class.fiber, FiberState::Matched);
    assert!(class.fiber_mismatches.is_empty());
    assert_eq!(class.worst_grade, Some(FiberGrade::Os2));
    assert_eq!(class.polarity, PolarityState::Correct);
    assert_eq!(budgets.findings().count(), 0);
    let _ = FiberType::SingleMode;
    // The whole 800G links name no lane on their faces, so their polarity is unknown and listed,
    // never passing; their fiber and loss are stated and known.
    let nic = class_from(budgets, "computer");
    assert_eq!(nic.fiber, FiberState::Matched);
    assert_eq!(nic.polarity, PolarityState::Unknown);
    assert!(nic.polarity_walk.is_none());
}

/// The least walked link of the class: its leaf, uplink and lane.
fn named_link(class: &OpticalClass) -> (usize, usize, usize) {
    let leaf_end = class
        .worst_link
        .split(" -> ")
        .find(|end| end.contains("/leaf/u"))
        .unwrap_or_else(|| panic!("{}", class.worst_link));
    let number = |after: &str, text: &str| -> usize {
        let rest = &text[text.find(after).unwrap() + after.len()..];
        rest.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap()
    };
    let leaf = number("leaves[", leaf_end);
    let uplink = number("/leaf/u", leaf_end);
    let lane = number(&format!("/leaf/u{uplink}_"), leaf_end);
    (leaf, uplink, lane)
}

#[test]
fn the_position_at_each_step_of_the_named_link_is_the_closed_form() {
    let compiled = compile_example();
    let class = class_from(&compiled.optical_budgets, "leaf");
    let (leaf, _uplink, lane) = named_link(class);
    let walk = class.polarity_walk.as_ref().unwrap();
    assert_eq!(walk.lane as usize, lane);
    assert!(walk.fault.is_none());
    // Mpo16: lane y transmits on position y and receives on 8 + y. The shuffle part crosses its
    // fiber: the transmit position lands on the receive position of the back lane (the leaf's
    // index); the frame and every cable keep their positions. The spine receives on 8 + leaf and
    // transmits on leaf.
    let (tx, rx) = (lane as u16, 8 + lane as u16);
    let crossed = |from: u16| -> u16 {
        if from == tx {
            8 + leaf as u16
        } else {
            leaf as u16
        }
    };
    assert_eq!(
        walk.transmit,
        [tx, tx, crossed(tx), crossed(tx), crossed(tx), crossed(tx)]
    );
    assert_eq!(
        walk.receive,
        [rx, rx, crossed(rx), crossed(rx), crossed(rx), crossed(rx)]
    );
    let maps: Vec<_> = walk.maps.iter().map(|m| m.map.as_str()).collect();
    assert_eq!(maps[0], "type_a");
    assert_eq!(
        maps[1],
        "front key_up_key_down, fiber_map crossed, back key_up_key_down"
    );
    assert_eq!(maps[2], "type_a");
    assert_eq!(maps[4], "type_a");
    assert_eq!(maps.len(), 5);
}

#[test]
fn the_composition_of_the_closed_form_holds_for_every_leaf_and_lane() {
    // The same path as pure position maps, for every leaf l and lane y of the octet, without the
    // engine: patch (type A), shuffle (keep, crossed, keep), trunk (type A), frame (one keeping
    // adapter), patch (type A).
    use fabric_model::connector_geometry::{standard_connector_profile, ConnectorType};
    use fabric_model::polarity::{self, FaceAdapter, FiberMap, Hop};
    use fabric_model::PolarityType;
    let mpo16 = standard_connector_profile(ConnectorType::Mpo16).unwrap();
    for leaf in 0..LEAVES {
        for lane in 0..LANES {
            let cable = |lane_in, lane_out| Hop::Cable {
                polarity: Some(PolarityType::TypeA),
                entry: &mpo16,
                exit: &mpo16,
                lane_in,
                lane_out,
            };
            let hops = [
                cable(lane, lane),
                Hop::Panel {
                    entry: &mpo16,
                    exit: &mpo16,
                    lane_in: lane,
                    lane_out: leaf,
                    adapter_in: Some(FaceAdapter::KeyUpKeyDown),
                    adapter_out: Some(FaceAdapter::KeyUpKeyDown),
                    map: Some(FiberMap::Crossed),
                },
                cable(leaf, leaf),
                Hop::Panel {
                    entry: &mpo16,
                    exit: &mpo16,
                    lane_in: leaf,
                    lane_out: leaf,
                    adapter_in: Some(FaceAdapter::KeyUpKeyDown),
                    adapter_out: Some(FaceAdapter::KeyUpKeyDown),
                    map: Some(FiberMap::Straight),
                },
                cable(leaf, leaf),
            ];
            let walk = polarity::trace(&mpo16, lane, &hops).unwrap();
            assert!(walk.fault.is_none(), "leaf {leaf} lane {lane}");
            let (tx, rx, back) = (lane as u16, 8 + lane as u16, leaf as u16);
            assert_eq!(
                walk.transmit,
                [tx, tx, 8 + back, 8 + back, 8 + back, 8 + back]
            );
            assert_eq!(walk.receive, [rx, rx, back, back, back, back]);
        }
    }
}

#[test]
fn under_the_mpo16_profile_only_type_a_keeps_each_lane() {
    // The finding for the MPO-12 follow-up of RT-ARCH-817 on MPO-16: type_b sends lane y to lane
    // 7 - y with transmit and receive swapped, and type_c lane y to lane y xor 1, so a lane
    // granular 8-lane cable of either is refused at bind; only type_a is admitted.
    use fabric_model::connector_geometry::{standard_connector_profile, ConnectorType};
    use fabric_model::polarity;
    use fabric_model::PolarityType;
    let mpo16 = standard_connector_profile(ConnectorType::Mpo16).unwrap();
    let identity: Vec<usize> = (0..LANES).collect();
    polarity::check_lane_map(PolarityType::TypeA, &mpo16, &identity).unwrap();
    let b = polarity::induced_lanes(PolarityType::TypeB, &mpo16).unwrap();
    assert!(b
        .iter()
        .enumerate()
        .all(|(y, l)| l.to_lane == 7 - y && l.swapped));
    let c = polarity::induced_lanes(PolarityType::TypeC, &mpo16).unwrap();
    assert!(c
        .iter()
        .enumerate()
        .all(|(y, l)| l.to_lane == (y ^ 1) && !l.swapped));
    assert!(polarity::check_lane_map(PolarityType::TypeB, &mpo16, &identity).is_err());
    assert!(polarity::check_lane_map(PolarityType::TypeC, &mpo16, &identity).is_err());
    // And at bind, naming the cable.
    let refused = with_spec(|s| {
        component(s, "lane-cable")["cable"]["polarity"] = json!("type_b");
    });
    let error = error_of(&refused);
    assert!(error.contains("type_b"), "{error}");
}

#[test]
fn the_shuffle_part_fiber_map_flipped_makes_every_lane_link_wrong() {
    let flipped = with_spec(|s| {
        component(s, "shuffle")["panel"]["fiber_map"] = json!("straight");
    });
    let strict = format!(
        "{:#}",
        compile_in(&flipped, ConstraintMode::Strict).unwrap_err()
    );
    assert!(strict.contains("polarity"), "{strict}");
    let warned = compile_in(&flipped, ConstraintMode::Warn).unwrap();
    let class = class_from(&warned.optical_budgets, "leaf");
    assert_eq!(class.polarity, PolarityState::Wrong);
    assert_eq!(class.links as usize, LEAVES * UPLINKS * LANES);
}

#[test]
fn a_multimode_cable_on_the_single_mode_path_is_a_type_mismatch() {
    let multimode = with_spec(|s| {
        component(s, "frame")["panel"]["fiber"] = json!("none");
        let cable = &mut component(s, "lane-cable")["cable"];
        cable["fiber"] = json!({"type": "multimode", "grade": "om4"});
    });
    let strict = format!(
        "{:#}",
        compile_in(&multimode, ConstraintMode::Strict).unwrap_err()
    );
    assert!(strict.contains("fiber"), "{strict}");
    let warned = compile_in(&multimode, ConstraintMode::Warn).unwrap();
    assert_eq!(
        class_from(&warned.optical_budgets, "leaf").fiber,
        FiberState::Mismatch
    );
}

#[test]
fn an_unstated_polarity_or_fiber_fact_is_unknown_never_passing() {
    let none = with_spec(|s| {
        component(s, "lane-cable")["cable"]
            .as_object_mut()
            .unwrap()
            .remove("polarity");
        component(s, "shuffle")["panel"]
            .as_object_mut()
            .unwrap()
            .remove("fiber_map");
    });
    let compiled = compile_in(&none, ConstraintMode::Strict).unwrap();
    let class = class_from(&compiled.optical_budgets, "leaf");
    assert_eq!(class.polarity, PolarityState::Unknown);
    assert!(class.unstated.iter().any(|u| u.term == "polarity"));
    assert!(class.unstated.iter().any(|u| u.term == "fiber_map"));
}

// ---- The latency bound (RT-ARCH-818) ----

fn forwarding(spec: &Value, name: &str, mode: &str) -> u64 {
    let mode = find(spec, name)["modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == mode)
        .unwrap()
        .clone();
    literal(&mode["forwarding_latency"])
}

fn delay(spec: &Value, name: &str) -> u64 {
    literal(&find(spec, name)["cable"]["propagation_delay"])
}

/// A cable's delay in half-picoseconds: millimeters at picoseconds per meter, rounded up to the
/// picosecond.
fn cable_half(length_mm: u64, ps_per_m: u64) -> u64 {
    2 * (u128::from(length_mm) * u128::from(ps_per_m)).div_ceil(1000) as u64
}

fn latency_domain(compiled: &Shuffle800gModel) -> &LatencyDomain {
    assert_eq!(compiled.latency_bounds.domains.len(), 1);
    &compiled.latency_bounds.domains[0]
}

#[test]
fn the_worst_pair_equals_the_closed_formula_and_the_classes_are_counted() {
    let compiled = compile_example();
    let spec = spec_value();
    let (link, lane) = (delay(&spec, "fiber"), delay(&spec, "lane-cable"));
    let (leaf800, leaf100, spine) = (
        forwarding(&spec, "leaf", "eth800"),
        forwarding(&spec, "leaf", "eth100"),
        forwarding(&spec, "spine", "eth100"),
    );
    // Computer to computer across leaves: per side the 3 m link, the 15 m patch, the 200 m trunk
    // and the 15 m patch to the spine; the two leaves and the spine are each crossed by two
    // internal edges of half the figure of their mode (a leaf's down edge is its eth800 mode,
    // its up edge its eth100 mode); the passive parts add what they state (0).
    let side = cable_half(NIC_MM, link)
        + cable_half(PATCH_MM, lane)
        + cable_half(TRUNK_MM, lane)
        + cable_half(SPINE_PATCH_MM, lane);
    let cross_half = 2 * side + 2 * (leaf800 + leaf100) + 2 * spine;
    let same_leaf_half = 2 * cable_half(NIC_MM, link) + 2 * leaf800;
    let domain = latency_domain(&compiled);
    assert_eq!(domain.state, LatencyState::WithinBound);
    assert!(domain.exact);
    assert_eq!(domain.terminals, (LEAVES * 2) as u64);
    assert_eq!(domain.worst_half_ps, cross_half);
    assert_eq!(domain.worst_ps, cross_half.div_ceil(2));
    assert_eq!(domain.max_ps, 30_000_000);
    assert_eq!(domain.margin_ps, Some(30_000_000 - domain.worst_ps as i64));
    // 120 pairs of 16 computers: 8 on one leaf and 112 across leaves; two classes.
    assert_eq!(domain.classes.len(), 2);
    let cross = &domain.classes[0];
    assert_eq!(cross.pairs, 112);
    assert_eq!(cross.worst_half_ps, cross_half);
    let devices = |class: &fabric_model::latency::LatencyClass| {
        class
            .path
            .iter()
            .filter(|s| s.kind == fabric_model::latency::LatencyStepKind::Device)
            .count()
    };
    assert_eq!(devices(cross), 3);
    let total: u64 = cross.contributions.iter().map(|c| c.latency_half_ps).sum();
    assert_eq!(total, cross_half);
    let by_component = |component: &str| {
        cross
            .contributions
            .iter()
            .filter(|c| c.component == format!("lane-shuffle-800g.{component}.v1"))
            .count()
    };
    assert_eq!(by_component("leaf"), 2);
    assert_eq!(by_component("spine"), 1);
    assert_eq!(by_component("fiber"), 2);
    assert_eq!(by_component("lane-cable"), 6);
    assert_eq!(by_component("shuffle"), 2);
    assert_eq!(by_component("frame"), 2);
    let same = &domain.classes[1];
    assert_eq!(same.pairs, 8);
    assert_eq!(same.worst_half_ps, same_leaf_half);
    assert_eq!(devices(same), 1);
}

#[test]
fn a_bound_one_picosecond_under_the_result_is_over_and_a_missing_figure_is_unknown() {
    let compiled = compile_example();
    let worst = latency_domain(&compiled).worst_ps;
    let tight = mutated(
        |d| d,
        |c| {
            c.replace(
                "RT_MAX_LATENCY_PS 30000000",
                &format!("RT_MAX_LATENCY_PS {}", worst - 1),
            )
        },
    );
    let error = error_of(&tight);
    assert!(error.contains("latency"), "{error}");
    // One figure of the path removed: the domain is unknown, never within the bound.
    let unknown = with_spec(|s| {
        mode_of(s, "spine", "eth100")
            .as_object_mut()
            .unwrap()
            .remove("forwarding_latency");
    });
    let compiled = compile_in(&unknown, ConstraintMode::Strict).unwrap();
    assert_eq!(latency_domain(&compiled).state, LatencyState::Unknown);
}
