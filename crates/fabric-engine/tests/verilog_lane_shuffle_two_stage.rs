#![cfg(feature = "verilog")]
//! The two-stage lane shuffle fabric (RT-ARCH-814 step 4b.3c-vocab), verified by analysis: the
//! wiring of `examples/designs/lane-shuffle-two-stage` is a closed form of its dimensions, and
//! the product's lane links, checks and failure sets must equal it. No saved expansion is read.
//!
//! Dimensions: one quad of four leaves (leaf l is front face l of every end-of-row part), UPLINKS
//! uplink ports of four 100G lanes per leaf, one 16-lane shuffle part per uplink index u, four
//! trunks per part, two spine halls of SPINES = 2 * UPLINKS spines. Lane y of leaf l's port u
//! leaves on trunk j = (l + y) mod 4 at lane position l, goes to spine hall j mod 2, and lands on
//! spine (2u + j div 2 + C * l) mod SPINES of that hall at single-lane port l, C = max(1,
//! 2 * UPLINKS div 4).
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const LEAVES: usize = 4;
const UPLINKS: usize = 2;
const HALLS: usize = 2;
const SPINES: usize = 2 * UPLINKS;
const C: usize = if (2 * UPLINKS) / 4 > 1 {
    (2 * UPLINKS) / 4
} else {
    1
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example() -> PathBuf {
    root().join("examples/designs/lane-shuffle-two-stage")
}

#[derive(Debug)]
struct ShuffleModel {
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

fn compile(design: &Path) -> anyhow::Result<ShuffleModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    physical::build_archive(design, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(ShuffleModel {
        fabric: stored.fabric()?,
        link_configurations: cable_configs_from_stored(&stored),
    })
}

fn compile_example() -> ShuffleModel {
    compile(&example().join("design.v")).unwrap()
}

/// One lane link of a leaf uplink port, read from the lowered connections.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Lane {
    leaf: usize,
    uplink: usize,
    lane: usize,
    hall: usize,
    spine: usize,
    port: usize,
    cables: BTreeSet<String>,
}

/// The first number between `open` and the next `]` after `key` in `path`.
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
        result.push(Lane {
            leaf: index_after(leaf, "leaves["),
            uplink: uplink.parse().unwrap(),
            lane: lane.parse().unwrap(),
            hall: index_after(spine, "halls["),
            spine: index_after(spine, "spines["),
            port: spine.rsplit("/p").next().unwrap().parse().unwrap(),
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
            for y in 0..4 {
                let j = (l + y) % 4;
                let spine = (2 * u + j / 2 + C * l) % SPINES;
                // Drop k of the cassette is the lane position of the trunk, which is l.
                let cables = [
                    format!("plane/eor/slots[{u}]/patches[{l}]/patch"),
                    format!("plane/eor/slots[{u}]/trunks[{j}]/trunk"),
                    format!("plane/cassettes[{u}]/tray/slots[{j}]/fibers[{l}]/cable"),
                ];
                result.push(Lane {
                    leaf: l,
                    uplink: u,
                    lane: y,
                    hall: j % 2,
                    spine,
                    port: l,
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
    assert_eq!(found.len(), LEAVES * UPLINKS * 4);
    assert_eq!(found, expected());
}

/// RT-ARCH-814 step 4b.5a: the lane links composed from the cable segments and passive wiring of
/// the term track equal the closed form above.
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
    assert_eq!(found.len(), LEAVES * UPLINKS * 4);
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
            UPLINKS * 4,
            "leaf {leaf} has every lane linked"
        );
        assert_eq!(
            distinct.len(),
            HALLS * SPINES,
            "leaf {leaf} reaches each spine once"
        );
    }
}

#[test]
fn the_four_lanes_of_one_port_end_on_four_different_spines() {
    let found = lanes(&compile_example().fabric);
    for leaf in 0..LEAVES {
        for uplink in 0..UPLINKS {
            let spines: BTreeSet<_> = found
                .iter()
                .filter(|l| l.leaf == leaf && l.uplink == uplink)
                .map(|l| (l.hall, l.spine))
                .collect();
            assert_eq!(spines.len(), 4, "leaf {leaf} port {uplink}");
        }
    }
}

#[test]
fn a_trunk_carries_four_leaves_two_of_each_row_onto_four_spines() {
    let found = lanes(&compile_example().fabric);
    let mut trunks: BTreeMap<String, Vec<&Lane>> = BTreeMap::new();
    for lane in &found {
        let trunk = lane.cables.iter().find(|c| c.ends_with("/trunk")).unwrap();
        trunks.entry(trunk.clone()).or_default().push(lane);
    }
    assert_eq!(trunks.len(), UPLINKS * 4);
    for (trunk, carried) in &trunks {
        assert_eq!(carried.len(), 4, "{trunk}");
        let leaves: BTreeSet<_> = carried.iter().map(|l| l.leaf).collect();
        assert_eq!(leaves.len(), 4, "{trunk}: four different leaves");
        // Rows are the pairs of leaves 0-1 and 2-3.
        let rows: Vec<_> = (0..2)
            .map(|row| leaves.iter().filter(|l| **l / 2 == row).count())
            .collect();
        assert_eq!(rows, vec![2, 2], "{trunk}: two leaves of each row");
        let spines: BTreeSet<_> = carried.iter().map(|l| (l.hall, l.spine)).collect();
        assert_eq!(spines.len(), 4, "{trunk}: four different spines");
        assert_eq!(
            carried
                .iter()
                .map(|l| l.hall)
                .collect::<BTreeSet<_>>()
                .len(),
            1,
            "{trunk}: one spine hall"
        );
    }
}

#[test]
fn every_spine_has_one_single_lane_port_per_leaf_on_the_same_port_number() {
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
        // One lane per leaf and uplink combination that lands here: exactly one per leaf.
        let per_leaf: BTreeMap<usize, Vec<usize>> =
            carried.iter().fold(BTreeMap::new(), |mut acc, l| {
                acc.entry(l.leaf).or_default().push(l.port);
                acc
            });
        assert_eq!(per_leaf.len(), LEAVES, "{spine:?}: every leaf");
        for (leaf, ports) in per_leaf {
            assert_eq!(ports, vec![leaf], "{spine:?}: leaf {leaf} on port {leaf}");
        }
    }
}

#[test]
fn spines_are_chassis_devices_with_a_parameterised_port_count() {
    let native = compile_example();
    let spines: Vec<_> = native
        .fabric
        .switches
        .iter()
        .filter(|s| s.tier == "spine")
        .collect();
    assert_eq!(spines.len(), HALLS * SPINES);
    assert!(spines.iter().all(|s| s.num_ports as usize == LEAVES));
    // The same design with a larger chassis: the port count follows the parameter, the used
    // ports stay the same (a spare port is a partial population the specification allows).
    let wide = mutated(
        |d| d.replace("SPINE_PORTS=LEAVES;", "SPINE_PORTS=2*LEAVES;"),
        |c| c,
    );
    let native = compile(&wide.path().join("design.v")).unwrap();
    let spines: Vec<_> = native
        .fabric
        .switches
        .iter()
        .filter(|s| s.tier == "spine")
        .collect();
    assert!(spines.iter().all(|s| s.num_ports as usize == 2 * LEAVES));
    assert_eq!(lanes(&native.fabric), expected());
}

#[test]
fn every_lane_link_is_100g_and_the_uplink_port_is_400g() {
    let native = compile_example();
    for lane in expected() {
        for cable in &lane.cables {
            let link = &native.link_configurations[cable];
            assert_eq!(link.rate_bps, Some(100_000_000_000), "{cable}");
        }
    }
    let optics: Vec<_> = native
        .fabric
        .transceivers
        .iter()
        .filter(|t| {
            t.device_path
                .as_deref()
                .is_some_and(|d| d.contains("/leaf"))
        })
        .collect();
    assert_eq!(optics.len(), LEAVES * UPLINKS);
    for optic in optics {
        assert_eq!(optic.capacity_bps, 400_000_000_000);
        assert_eq!(optic.connector_types, vec!["Mpo12"]);
        assert_eq!(optic.connector_lane_ports[0].len(), 4);
    }
    // The downlinks stay link granular 400G: one 400G fiber per computer.
    let fibers: Vec<_> = native
        .link_configurations
        .iter()
        .filter(|(name, _)| name.contains("/hosts["))
        .collect();
    assert_eq!(fibers.len(), LEAVES * 2);
    assert!(fibers
        .iter()
        .all(|(_, link)| link.rate_bps == Some(400_000_000_000)));
}

#[test]
fn the_shuffle_part_is_one_fixed_lane_level_wiring() {
    let native = compile_example();
    let shuffles: Vec<_> = native
        .fabric
        .panels
        .iter()
        .filter(|p| p.panel_type == "lane-shuffle.shuffle.v1")
        .collect();
    assert_eq!(shuffles.len(), UPLINKS);
    let mapping: Vec<u32> = (0..16)
        .map(|k| {
            let (i, y) = (k / 4, k % 4);
            (((i + y) % 4) * 4 + i) as u32
        })
        .collect();
    for panel in &shuffles {
        assert_eq!(
            panel.part.as_ref().map(|p| p.part_number.as_str()),
            Some("CONFIGURED-LANE-SHUFFLE-4X4")
        );
        assert_eq!(
            panel.wiring,
            Some(fabric_model::schema::WiringPattern::Structured(
                fabric_model::schema::WiringPatternStructured::LaneShuffle {
                    lanes: 4,
                    mapping: mapping.clone()
                }
            ))
        );
        // Each back face holds one lane from each front face.
        for back in 0..4u32 {
            let fronts: BTreeSet<_> = mapping
                .iter()
                .enumerate()
                .filter(|(_, b)| **b / 4 == back)
                .map(|(f, _)| f / 4)
                .collect();
            assert_eq!(fronts.len(), 4, "back face {back}");
        }
    }
    // One cassette per trunk, each a straight-through breakout of one 4-lane face.
    let cassettes = native
        .fabric
        .panels
        .iter()
        .filter(|p| p.panel_type == "lane-shuffle.cassette.v1")
        .count();
    assert_eq!(cassettes, UPLINKS * 4);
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

/// The example in a temporary directory with its design text and specification rewritten.
fn mutated_with(
    design: impl Fn(String) -> String,
    constraints: impl Fn(String) -> String,
    spec: impl Fn(&mut serde_json::Value),
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_dir(&example(), temp.path());
    let text = fs::read_to_string(temp.path().join("design.v")).unwrap();
    fs::write(temp.path().join("design.v"), design(text)).unwrap();
    let text = fs::read_to_string(temp.path().join("constraints.tcl")).unwrap();
    fs::write(temp.path().join("constraints.tcl"), constraints(text)).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root().join("specifications/configured/lane-shuffle-two-stage.json"))
            .unwrap(),
    )
    .unwrap();
    spec(&mut value);
    fs::write(
        temp.path().join("spec.json"),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join("design.json")).unwrap())
            .unwrap();
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

fn mutated(
    design: impl Fn(String) -> String,
    constraints: impl Fn(String) -> String,
) -> tempfile::TempDir {
    mutated_with(design, constraints, |_| {})
}

fn error_of(temp: &tempfile::TempDir) -> String {
    format!("{:#}", compile(&temp.path().join("design.v")).unwrap_err())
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
fn bandwidth_checks_sum_the_lane_rates() {
    // 800G of downlinks against 8 x 100G of lanes is exactly 1:1; leaving one lane out of the
    // uplink set makes it 8:7, which {1 1} refuses.
    let short = mutated(
        |d| d,
        |c| c.replace("for {set k 0} {$k<8}", "for {set k 0} {$k<7}"),
    );
    let error = error_of(&short);
    assert!(
        error.contains("exceed aggregate bandwidth bounds"),
        "{error}"
    );
}

#[test]
fn a_lane_left_unconnected_is_a_dangling_end() {
    let dropped = mutated(
        |d| {
            d.replace(
                "for(i=0;i<4;i=i+1) begin:fibers",
                "for(i=0;i<3;i=i+1) begin:fibers",
            )
        },
        |c| c,
    );
    let error = error_of(&dropped);
    assert!(error.contains("dangling"), "{error}");
}

#[test]
fn the_shuffle_wiring_must_stay_a_bijection() {
    let broken = mutated_with(
        |d| d,
        |c| c,
        |spec| {
            for component in spec["components"].as_array_mut().unwrap() {
                if component["id"] == "lane-shuffle.shuffle.v1" {
                    component["panel"]["wiring"]["mapping"][1] = serde_json::json!(0);
                }
            }
        },
    );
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

/// The lane links a set of failed cables takes down, as (leaf, uplink, lane) of each.
fn lost_by_cables(graph: &Graph, fabric: &fabric_model::FabricDef, cables: &[String]) -> Vec<Lane> {
    let mut failed = fabric_graph::FailureSet::new();
    for cable in cables {
        failed.merge(&graph.graph.fail_cable_by_name(cable).unwrap());
    }
    lost_by_failure(graph, fabric, &failed)
}

/// The failure unit at `paths` (their union), by the new entry point.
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
                lanes(fabric)
                    .into_iter()
                    .filter(|l| l.cables == connection.segment_cable_ids.iter().cloned().collect()),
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

#[test]
fn a_trunk_fails_four_lanes_one_per_leaf() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    for u in 0..UPLINKS {
        for j in 0..4 {
            let lost = lost_by_cables(
                &graph,
                &native.fabric,
                &[format!("plane/eor/slots[{u}]/trunks[{j}]/trunk")],
            );
            assert_eq!(lost.len(), 4, "trunk {u}/{j}");
            assert_eq!(per_leaf(&lost), (0..4).map(|l| (l, 1)).collect());
            assert!(lost.iter().all(|l| l.uplink == u));
        }
    }
}

#[test]
fn a_breakout_cassette_fails_the_four_lanes_of_its_trunk() {
    // The cassette is passive and has no vertex; the scope at its path fails the trunk end and
    // its four single-lane cables, which together carry exactly the trunk's four lanes.
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let unit = scope(
        &graph,
        &native.fabric,
        &["plane/cassettes[1]/tray/slots[2]/cassette"],
    );
    assert_eq!(
        (unit.devices, unit.passive_parts, unit.cables.len()),
        (0, 1, 5)
    );
    let lost = lost_by_failure(&graph, &native.fabric, &unit.failure);
    assert_eq!(lost.len(), 4);
    assert_eq!(per_leaf(&lost), (0..4).map(|l| (l, 1)).collect());
    assert_eq!(
        lost.iter()
            .map(|l| (l.hall, l.spine))
            .collect::<BTreeSet<_>>()
            .len(),
        4,
        "the four lanes of a cassette land on four spines"
    );
    // The same set as the union of its face cables, built by hand.
    let mut cables = vec!["plane/eor/slots[1]/trunks[2]/trunk".to_owned()];
    cables.extend((0..4).map(|k| format!("plane/cassettes[1]/tray/slots[2]/fibers[{k}]/cable")));
    let mut by_hand = fabric_graph::FailureSet::new();
    for cable in &cables {
        by_hand.merge(&graph.graph.fail_cable_by_name(cable).unwrap());
    }
    assert_eq!(unit.failure.edges, by_hand.edges);
    assert!(unit.failure.vertices.is_empty());
}

#[test]
fn a_single_lane_cable_fails_exactly_one_lane() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = lost_by_cables(
        &graph,
        &native.fabric,
        &["plane/cassettes[0]/tray/slots[1]/fibers[3]/cable".to_owned()],
    );
    assert_eq!(lost.len(), 1);
    assert_eq!((lost[0].leaf, lost[0].uplink, lost[0].lane), (3, 0, 2));
}

#[test]
fn a_shuffle_part_fails_sixteen_lanes_four_per_leaf() {
    // The 16-lane part has no vertex either: the scope at its path fails the eight cables on its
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
            (0, 1, 8)
        );
        let lost = lost_by_failure(&graph, &native.fabric, &unit.failure);
        assert_eq!(lost.len(), 16, "part {u}");
        assert_eq!(per_leaf(&lost), (0..4).map(|l| (l, 4)).collect());
        let mut cables: Vec<String> = (0..4)
            .map(|l| format!("plane/eor/slots[{u}]/patches[{l}]/patch"))
            .collect();
        cables.extend((0..4).map(|j| format!("plane/eor/slots[{u}]/trunks[{j}]/trunk")));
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
fn a_trunk_cut_by_its_patch_cable_fails_the_lanes_of_one_leaf_port() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let lost = lost_by_cables(
        &graph,
        &native.fabric,
        &["plane/eor/slots[1]/patches[2]/patch".to_owned()],
    );
    assert_eq!(lost.len(), 4);
    assert!(lost.iter().all(|l| l.leaf == 2 && l.uplink == 1));
}

#[test]
fn a_spine_and_a_spine_hall_fail_their_lane_links() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let found = lanes(&native.fabric);
    // A spine is a device: every vertex it owns fails, and the lanes it terminates are one per
    // leaf; nothing else is lost.
    let device = "plane/halls[1]/spines[2]/spine";
    let node = graph.graph.hierarchy_node_by_path(device).unwrap().unwrap();
    let vertices: Vec<_> = node.subtree_vertices().iter().map(|v| v.id()).collect();
    assert!(!vertices.is_empty());
    let analyzer = fabric_analysis::failure::FailureSimulator::new(&graph.graph).unwrap();
    let by_vertex = graph.graph.fail_vertices(vertices);
    let impact = analyzer.analyze_failure(&by_vertex);
    assert_eq!(impact.lost_required_pairs, 0);
    // The scope at the device's path is the same failure set as failing its vertices.
    let unit = scope(&graph, &native.fabric, &[device]);
    assert_eq!(
        (unit.devices, unit.passive_parts, unit.cables.len()),
        (1, 0, 0)
    );
    assert_eq!(unit.failure.vertices, by_vertex.vertices);
    assert_eq!(unit.failure.edges, by_vertex.edges);
    assert_eq!(
        per_leaf(&lost_by_failure(&graph, &native.fabric, &unit.failure)),
        (0..4).map(|l| (l, 1)).collect()
    );
    let lost: Vec<_> = found
        .iter()
        .filter(|l| (l.hall, l.spine) == (1, 2))
        .cloned()
        .collect();
    assert_eq!(per_leaf(&lost), (0..4).map(|l| (l, 1)).collect());
    // A spine hall: every leaf keeps half of its lanes.
    for hall in 0..HALLS {
        let lost: Vec<_> = found.iter().filter(|l| l.hall == hall).cloned().collect();
        assert_eq!(
            per_leaf(&lost),
            (0..4).map(|l| (l, UPLINKS * 4 / 2)).collect()
        );
        // The scope at the hall's path fails its spines and gives the same lanes lost: every
        // leaf keeps half its lanes, every uplink port 2 of 4, and no pair is lost.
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
                assert_eq!(4 - gone, 2, "leaf {leaf} uplink port {uplink}");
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
fn a_scope_of_both_shuffle_parts_loses_the_plane() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let unit = scope(
        &graph,
        &native.fabric,
        &["plane/eor/slots[0]/part", "plane/eor/slots[1]/part"],
    );
    let lost = lost_by_failure(&graph, &native.fabric, &unit.failure);
    assert_eq!(lost.len(), LEAVES * UPLINKS * 4);
    assert_eq!(per_leaf(&lost), (0..4).map(|l| (l, UPLINKS * 4)).collect());
    let analyzer = fabric_analysis::failure::FailureSimulator::new(&graph.graph).unwrap();
    assert!(
        analyzer.analyze_failure(&unit.failure).lost_required_pairs > 0,
        "with every lane gone the leaves lose each other"
    );
    // The two stages as path prefixes: the shuffle tray `plane/eor` holds the parts and their
    // cables, the cassette trays `plane/cassettes[u]` hold the cassettes and theirs.
    let stage = scope(
        &graph,
        &native.fabric,
        &["plane/eor", "plane/cassettes[0]", "plane/cassettes[1]"],
    );
    assert_eq!(stage.passive_parts, 2 * (1 + 4));
    assert_eq!(
        lost_by_failure(&graph, &native.fabric, &stage.failure).len(),
        LEAVES * UPLINKS * 4
    );
}

#[test]
fn the_cassettes_of_one_spine_hall_leave_every_leaf_half_its_lanes() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let analyzer = fabric_analysis::failure::FailureSimulator::new(&graph.graph).unwrap();
    // Trunk j goes to hall j % 2, so the cassettes of hall h are the trunks j with j % 2 == h of
    // every part. They share no path prefix, so the unit is a list of scopes.
    for hall in 0..HALLS {
        let paths: Vec<String> = (0..UPLINKS)
            .flat_map(|u| {
                (0..4)
                    .filter(move |j| j % 2 == hall)
                    .map(move |j| format!("plane/cassettes[{u}]/tray/slots[{j}]/cassette"))
            })
            .collect();
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        let unit = scope(&graph, &native.fabric, &refs);
        assert_eq!(unit.passive_parts, UPLINKS * 2);
        let lost = lost_by_failure(&graph, &native.fabric, &unit.failure);
        assert_eq!(
            per_leaf(&lost),
            (0..4).map(|l| (l, UPLINKS * 4 / 2)).collect()
        );
        assert!(lost.iter().all(|l| l.hall == hall));
        assert_eq!(
            analyzer.analyze_failure(&unit.failure).lost_required_pairs,
            0
        );
    }
}

#[test]
fn a_cable_is_the_smallest_scope() {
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
    assert_eq!(per_leaf(&lost), (0..4).map(|l| (l, 1)).collect());
    assert_eq!(
        unit.failure.edges,
        graph
            .graph
            .fail_cable_by_name("plane/eor/slots[0]/trunks[1]/trunk")
            .unwrap()
            .edges
    );
}

#[test]
fn a_path_that_names_nothing_is_an_error_with_the_nearest_names() {
    let native = compile_example();
    let graph = graph_of(&native.fabric);
    let error = graph
        .graph
        .fail_scope(Some(&native.fabric), "plane/eor/slots[7]/part")
        .unwrap_err()
        .to_string();
    assert!(error.contains("plane/eor/slots[7]/part"), "{error}");
    assert!(error.contains("Nearest names"), "{error}");
    assert!(error.contains("'plane/eor/slots[0]'"), "{error}");
    assert!(error.contains("'plane/eor/slots[1]'"), "{error}");
    // A prefix that is not a whole path segment is not a unit.
    assert!(graph
        .graph
        .fail_scope(Some(&native.fabric), "plane/eor/slots[0]/par")
        .is_err());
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
        let j = (lane.leaf + lane.lane) % 4;
        let want: BTreeSet<String> = [
            format!("plane/eor/slots[{}]/part", lane.uplink),
            format!("plane/cassettes[{}]/tray/slots[{j}]/cassette", lane.uplink),
        ]
        .into_iter()
        .collect();
        assert_eq!(crossed, want, "{lane:?}");
    }
}

// ---- Shuffle and cassette trays (RT-ARCH-814 step 4b.3g) ----

fn edit_component(value: &mut serde_json::Value, id: &str, edit: impl Fn(&mut serde_json::Value)) {
    let component = value["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == id)
        .unwrap();
    edit(component);
}

#[test]
fn whole_fabric_materialize_places_the_trays_and_their_modules_by_formula() {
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
    // One shuffle tray holds the UPLINKS parts; each part's four cassettes sit in a tray of their
    // own: UPLINKS + 1 trays of 1U with 4 positions, at U1 and U2 + u.
    let trays: BTreeMap<_, _> = view
        .rack_equipment
        .iter()
        .filter(|item| item.role == fabric_model::RackEquipmentRole::ModuleTray)
        .map(|item| (item.path.as_str(), item))
        .collect();
    assert_eq!(trays.len(), 1 + UPLINKS);
    let mut stand = vec![("plane/eor".to_owned(), 1)];
    stand.extend((0..UPLINKS).map(|u| (format!("plane/cassettes[{u}]/tray"), 2 + u as u32)));
    for (path, start) in &stand {
        let tray = trays[path.as_str()];
        assert_eq!(
            (
                tray.height_u,
                tray.module_positions,
                tray.rack_path.as_str()
            ),
            (1, Some(4), "plane"),
            "{path}"
        );
        assert_eq!(view.device_rack_placements[path].start_u, *start, "{path}");
    }
    // Every panel states exactly one of a height and a tray position (no panel here is
    // mounted directly in the rack): the parts and the cassettes are modules.
    assert_eq!(view.panels.len(), UPLINKS + 4 * UPLINKS);
    let by_id: BTreeMap<&str, _> = view.panels.iter().map(|p| (p.id.as_str(), p)).collect();
    for panel in &view.panels {
        assert!(
            panel.height_u.is_none() && panel.tray.is_some(),
            "{}",
            panel.id
        );
    }
    for u in 0..UPLINKS {
        let at = by_id[format!("plane/eor/slots[{u}]/part").as_str()]
            .tray
            .as_ref()
            .unwrap();
        assert_eq!((at.tray_id.as_str(), at.position), ("plane/eor", u as u32));
        for j in 0..4 {
            let id = format!("plane/cassettes[{u}]/tray/slots[{j}]/cassette");
            let at = by_id[id.as_str()].tray.as_ref().unwrap();
            assert_eq!(
                (at.tray_id.clone(), at.position),
                (format!("plane/cassettes[{u}]/tray"), j as u32),
                "{id}"
            );
        }
    }
}

#[test]
fn a_module_that_states_rack_units_or_overfills_its_tray_is_refused_naming_the_part_and_the_tray() {
    // A cassette that states a height of its own sits in a tray that carries the height.
    let tall = mutated_with(
        |d| d,
        |c| c,
        |spec| {
            edit_component(spec, "lane-shuffle.cassette.v1", |c| {
                c["facts"] = serde_json::json!({
                    "rack_units": {"value": {"literal": 1}, "unit": "rack_units"}
                });
            })
        },
    );
    let error = error_of(&tall);
    assert!(
        error.contains("plane/cassettes[0]/tray/slots[0]/cassette")
            && error.contains("sits in tray plane/cassettes[0]/tray")
            && error.contains("must not state rack_units"),
        "{error}"
    );
    // A tray of 3 positions holds three of the four cassettes.
    let small = mutated_with(
        |d| d,
        |c| c,
        |spec| {
            edit_component(spec, "lane-shuffle.tray-1u4.v1", |c| {
                c["facts"]["module_positions"] =
                    serde_json::json!({"value": {"literal": 3}, "unit": "count"});
            })
        },
    );
    let error = error_of(&small);
    assert!(
        error.contains("plane/cassettes[0]/tray holds at most 3 modules")
            && error.contains("slots[3]/cassette would be module 4"),
        "{error}"
    );
}

#[test]
fn a_panel_in_no_module_tray_without_rack_units_names_both_remedies_at_materialization() {
    // The tray states no module positions, so it holds no modules; its panels are then rack
    // inventory with no height.
    let plain = mutated_with(
        |d| d,
        |c| {
            c.replace("    set_property RT_RACK_U 1 [get_cells eor]\n", "")
                .replace(
                    "        set_property RT_RACK_U [expr {2+$u}] [get_cells [format {cassettes[%d]/tray} $u]]\n",
                    "",
                )
        },
        |spec| {
            edit_component(spec, "lane-shuffle.tray-1u4.v1", |c| {
                c["facts"]
                    .as_object_mut()
                    .unwrap()
                    .remove("module_positions");
            })
        },
    );
    let compiled = compile(&plain.path().join("design.v")).unwrap();
    let error = format!(
        "{:#}",
        fabric_engine::materialization::materialize(
            &compiled.fabric,
            fabric_model::MaterializeDefaults::default()
        )
        .unwrap_err()
    );
    assert!(
        error.contains("requires an explicit positive height_u")
            && error.contains("module tray")
            && error.contains("rack_units")
            && error.contains("module_positions"),
        "{error}"
    );
}

#[test]
fn a_module_is_placed_by_its_tray_never_by_rack_units_of_its_own() {
    let placed = mutated(
        |d| d,
        |c| {
            c.replacen(
                "    set_property RT_RACK_U 1 [get_cells eor]\n",
                "    set_property RT_RACK_U 1 [get_cells eor]\n    set_property RT_RACK_U 9 [get_cells {eor/slots[0]/part}]\n",
                1,
            )
        },
    );
    let error = error_of(&placed);
    assert!(
        error.contains("eor/slots[0]/part") && error.contains("has no rack height of its own"),
        "{error}"
    );
}
