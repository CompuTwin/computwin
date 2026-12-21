//! RT-ARCH-814 step 7d: every flat design check is "compute a summary, then word the summary".
//!
//! For each design the check's own result must equal the result of wording a clone of its
//! summary: the word reads nothing but the summary. The designs together make every row pass,
//! warn and fail at least once. A reduced 2GW pins the six rows of the design's column
//! "2 halls 2x2".

use std::collections::BTreeSet;
use std::path::Path;

use fabric_analysis::check_summary::*;
use fabric_analysis::StaticComponentIndex;
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract,
    SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_model::FabricDef;
use fabric_validate::domains::{DomainDescriptors, MemberKind};
use fabric_validate::graph::{
    production_graph_checks_for, summarize_fabric_only_reachability,
    summarize_full_mesh_reachability, summarize_no_bridges, summarize_no_partitions,
    summarize_uniform_degree, word_no_bridges, word_no_partitions, word_reachability,
    word_uniform_degree, PreparedGraphTierFacts,
};
use fabric_validate::{CheckResult, GraphContext};
use fabric_verify::placement_diagnostics::{
    diagnose_rack_placement_coverage, summarize_rack_placement_coverage,
    word_rack_placement_coverage,
};
use fabric_verify::structure_cable_diagnostics::{
    diagnose_structure_cable_length_feasibility, summarize_cable_length_feasibility,
    word_cable_length_feasibility,
};

// ----------------------------------------------------------------------------
// Comparison
// ----------------------------------------------------------------------------

/// Every field of a row: message, details, severity, passed, recommendation, stage, name, and the
/// native location.
fn same(context: &str, flat: &CheckResult, worded: &CheckResult) {
    assert_eq!(
        serde_json::to_value(flat).unwrap(),
        serde_json::to_value(worded).unwrap(),
        "{context}: {}",
        flat.check_name()
    );
    assert_eq!(flat.message, worded.message, "{context}");
    assert_eq!(flat.details, worded.details, "{context}");
    assert_eq!(flat.severity, worded.severity, "{context}");
    assert_eq!(flat.passed, worded.passed, "{context}");
    assert_eq!(
        flat.recommendation
            .as_ref()
            .map(|recommendation| &recommendation.explanation),
        worded
            .recommendation
            .as_ref()
            .map(|recommendation| &recommendation.explanation),
        "{context}"
    );
    assert_eq!(flat.stage(), worded.stage(), "{context}");
    assert_eq!(
        format!("{:?}", flat.native_location()),
        format!("{:?}", worded.native_location()),
        "{context}"
    );
}

/// `(row, passed, severity)` of every row seen.
#[derive(Default)]
struct Seen(BTreeSet<(String, bool, String)>);

impl Seen {
    fn note(&mut self, row: &CheckResult) {
        self.0.insert((
            row.check_name().to_string(),
            row.passed,
            format!("{:?}", row.severity),
        ));
    }

    fn has(&self, row: &str, passed: bool, severity: &str) -> bool {
        self.0
            .contains(&(row.to_string(), passed, severity.to_string()))
    }
}

/// Summarize, clone, word the clone: the flat row must equal it.
fn round_trip<S: Clone + PartialEq + std::fmt::Debug>(
    summary: S,
    word: impl Fn(&S) -> CheckResult,
) -> CheckResult {
    let copy = summary.clone();
    assert_eq!(summary, copy);
    word(&copy)
}

/// All five graph rows of `graph`, flat and worded from their summaries, on both the plain and
/// the prepared path of the check.
fn graph_rows(
    context: &str,
    graph: &FabricGraph,
    descriptors: &DomainDescriptors,
    seen: &mut Seen,
) {
    let ctx = GraphContext { graph };
    let components = StaticComponentIndex::build(graph).unwrap();
    let facts = PreparedGraphTierFacts::build(graph).unwrap();
    let mut rows = 0;
    for check in production_graph_checks_for(descriptors.clone()) {
        let name = check.descriptor().name();
        let worded = match name {
            "graph.full_mesh_reachability" => round_trip(
                summarize_full_mesh_reachability(graph, descriptors),
                word_reachability,
            ),
            "graph.fabric_only_reachability" => round_trip(
                summarize_fabric_only_reachability(graph, descriptors),
                word_reachability,
            ),
            "graph.no_partitions" => round_trip(
                summarize_no_partitions(graph, descriptors),
                word_no_partitions,
            ),
            "graph.no_bridges" => {
                round_trip(summarize_no_bridges(graph, descriptors), word_no_bridges)
            }
            "graph.uniform_degree" => {
                round_trip(summarize_uniform_degree(graph), word_uniform_degree)
            }
            other => panic!("unexpected production graph check {other}"),
        };
        let flat = check.check(&ctx);
        same(context, &flat, &worded);
        same(
            &format!("{context} (prepared)"),
            &check.check_prepared(&components, &facts),
            &worded,
        );
        seen.note(&flat);
        rows += 1;
    }
    assert_eq!(rows, 5, "{context}");
}

/// The two rows of `fabric-verify` that read the model.
fn model_rows(context: &str, fabric: &FabricDef, seen: &mut Seen) {
    let flat = diagnose_structure_cable_length_feasibility(fabric);
    let worded = round_trip(
        summarize_cable_length_feasibility(fabric),
        word_cable_length_feasibility,
    );
    same(context, &flat, &worded);
    seen.note(&flat);

    let flat = diagnose_rack_placement_coverage(fabric);
    let worded = round_trip(summarize_rack_placement_coverage(fabric), |summary| {
        match word_rack_placement_coverage(summary) {
            Some(row) => row,
            None => CheckResult::default_marker(),
        }
    });
    match flat {
        Some(flat) => {
            same(context, &flat, &worded);
            seen.note(&flat);
        }
        None => assert!(
            worded.is_marker(),
            "{context}: a row where the flat check has none"
        ),
    }
}

/// A stand-in for "no row" in the comparison above.
trait Marker {
    fn default_marker() -> CheckResult;
    fn is_marker(&self) -> bool;
}

impl Marker for CheckResult {
    fn default_marker() -> CheckResult {
        fabric_validate::CheckDescriptor::new("marker", fabric_validate::PipelineStage::Graph)
            .pass("no row")
    }

    fn is_marker(&self) -> bool {
        self.check_name() == "marker"
    }
}

// ----------------------------------------------------------------------------
// Designs
// ----------------------------------------------------------------------------

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn compile(path: &Path) -> Option<FabricDef> {
    let archive = tempfile::tempdir().ok()?;
    fabric_engine::model_store::physical::build_archive(
        path,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .ok()?;
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).ok()?;
    fabric_engine::model_store::physical::load_primary(&db)
        .ok()?
        .fabric()
        .ok()
}

fn lower(fabric: &FabricDef) -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("summary.graph");
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &path,
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(&path).unwrap();
    (directory, graph)
}

/// Compiled designs: fixtures first, then examples. Designs that do not compile on their own
/// (the fixtures that stand for a refusal) are skipped; the test counts how many ran.
const COMPILED: &[&str] = &[
    "tests/fixtures/verilog/direct/design.v",
    "tests/fixtures/verilog/panels/design.v",
    "tests/fixtures/verilog/panel-racks/design.v",
    "tests/fixtures/verilog/panel-breakout/design.v",
    "tests/fixtures/verilog/single-panel-route/design.v",
    "tests/fixtures/verilog/lane-trace-direct/design.v",
    "tests/fixtures/verilog/lane-trace-panels/design.v",
    "tests/fixtures/verilog/cable-harness/design.v",
    "tests/fixtures/verilog/multilane-harness/design.v",
    "tests/fixtures/verilog/ref-torus-4x4/design.v",
    "tests/fixtures/verilog/two-tori/design.v",
    "tests/fixtures/verilog/binary-cable-shuffle/design.v",
    "tests/fixtures/verilog/connectivity-identities/design.v",
    "tests/fixtures/verilog/faceplate-numbering/design.v",
    "tests/fixtures/verilog/progression/design.v",
    "tests/fixtures/verilog/warning-disclosures/design.v",
    "tests/fixtures/verilog/custom-pairing-hosts-in-one-plane/design.v",
    "tests/fixtures/verilog/facility-constraints/design.v",
    "examples/designs/fat-tree-k4/design.v",
    "examples/designs/rack-to-chip/design.v",
    "examples/designs/minimal-leaf-spine/design.v",
    "examples/designs/nvl72-two-racks/design.v",
];

#[test]
fn every_compiled_design_words_its_rows_from_the_summaries() {
    let mut seen = Seen::default();
    let mut ran = 0;
    for design in COMPILED {
        let Some(fabric) = compile(&root().join(design)) else {
            eprintln!("skipped (does not compile on its own): {design}");
            continue;
        };
        let descriptors = DomainDescriptors::from_fabric(&fabric);
        let (_directory, graph) = lower(&fabric);
        graph_rows(design, &graph, &descriptors, &mut seen);
        model_rows(design, &fabric, &mut seen);
        ran += 1;
    }
    assert!(ran >= 12, "only {ran} designs ran");
    // The rows of compiled designs seen so far: the hand-built designs below fill the rest.
    assert!(seen.has("graph.full_mesh_reachability", true, "Info"));
    assert!(seen.has("graph.uniform_degree", true, "Info"));
}

// ----------------------------------------------------------------------------
// Hand-built graphs
// ----------------------------------------------------------------------------

struct Device {
    name: &'static str,
    kind: HierarchyKind,
    tier: bool,
}

struct Spec {
    devices: Vec<Device>,
    /// (path, type, owner device)
    vertices: Vec<(String, NodeType, &'static str)>,
    /// Switches whose ports (the vertices of type LeafPort, GenericPort) forward through a
    /// crossbar named `{switch}#crossbar`.
    crossbars: Vec<&'static str>,
    /// (left, right, cable name, strands)
    cables: Vec<(String, String, String, u16)>,
    scope: ReachabilityScopeContract,
}

fn build(spec: Spec) -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("hand.graph");
    let mut vertices = spec.vertices.clone();
    for switch in &spec.crossbars {
        vertices.push((format!("{switch}#crossbar"), NodeType::CrossbarPort, switch));
    }
    // GraphIR stores each node type as one contiguous index range.
    vertices.sort_by_key(|(_, node_type, _)| *node_type as u8);
    let forwarding: Vec<(String, &'static str)> = vertices
        .iter()
        .filter(|(_, node_type, owner)| {
            spec.crossbars.contains(owner)
                && matches!(node_type, NodeType::LeafPort | NodeType::GenericPort)
        })
        .map(|(path, _, owner)| (path.clone(), *owner))
        .collect();
    let mut builder = GraphBuilder::new(
        &path,
        TopologyMetadata {
            name: "hand_built".into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: (forwarding.len() + spec.cables.len() * 2) as u64,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("test-root-id");
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "opaque-test-root",
    )];
    for (index, device) in spec.devices.iter().enumerate() {
        let mut node = HierarchyNodeSpec::new(
            HierarchyNodeId::from_stable_name(device.name),
            Some(root),
            device.kind,
            index as u32,
            index as u32 + 1,
            device.name,
        );
        if device.tier {
            node.switch_tier = Some(SwitchTierAssignment {
                ordinal: 0,
                role: SwitchTierRole::Leaf,
                name: "leaf".into(),
            });
        }
        hierarchy.push(node);
    }
    builder.set_typed_identity(hierarchy, spec.scope).unwrap();
    for (vertex, node_type, owner) in &vertices {
        builder
            .add_vertex(
                VertexId::from_path(vertex),
                VertexAttrs::new(*node_type, vertex.as_str())
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (port, switch) in &forwarding {
        let left = VertexId::from_path(port);
        let right = VertexId::from_path(&format!("{switch}#crossbar"));
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(left, right, 0),
                left,
                right,
                HierarchyNodeId::from_stable_name(switch),
            )
            .unwrap();
    }
    for (left, right, name, strands) in &spec.cables {
        let (left, right) = (VertexId::from_path(left), VertexId::from_path(right));
        for strand in 0..*strands {
            builder
                .add_edge(
                    EdgeId::from_vertices(left, right, strand),
                    left,
                    right,
                    EdgeAttrs::new(name.as_str(), 0, 100)
                        .with_segment_cable_names(vec![name.clone()]),
                )
                .unwrap();
        }
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(&path).unwrap();
    (directory, graph)
}

const N0: &str = "hall0/n0.nic";
const N1: &str = "hall0/n1.nic";
const M0: &str = "hall1/m0.nic";
const M1: &str = "hall1/m1.nic";

fn domain(members: &[&str]) -> ReachabilityDomain {
    ReachabilityDomain::new(
        members
            .iter()
            .map(|path| VertexId::from_path(path))
            .collect(),
    )
}

/// Two halls, each with two hosts on a leaf; `connect` cables the leaves together.
fn two_halls(scope: ReachabilityScopeContract, connect: bool) -> (tempfile::TempDir, FabricGraph) {
    let device = |name, kind, tier| Device { name, kind, tier };
    let mut cables = vec![
        (N0.into(), "leafA.p0".into(), "att-n0".into(), 1),
        (N1.into(), "leafA.p1".into(), "att-n1".into(), 1),
        (M0.into(), "leafB.p0".into(), "att-m0".into(), 1),
        (M1.into(), "leafB.p1".into(), "att-m1".into(), 1),
    ];
    if connect {
        cables.push(("leafA.p2".into(), "leafB.p2".into(), "inter-hall".into(), 1));
    }
    build(Spec {
        devices: vec![
            device("hall0/n0", HierarchyKind::Compute, false),
            device("hall0/n1", HierarchyKind::Compute, false),
            device("leafA", HierarchyKind::Switch, true),
            device("hall1/m0", HierarchyKind::Compute, false),
            device("hall1/m1", HierarchyKind::Compute, false),
            device("leafB", HierarchyKind::Switch, true),
        ],
        vertices: vec![
            (N0.into(), NodeType::ComputeNic, "hall0/n0"),
            (N1.into(), NodeType::ComputeNic, "hall0/n1"),
            (M0.into(), NodeType::ComputeNic, "hall1/m0"),
            (M1.into(), NodeType::ComputeNic, "hall1/m1"),
            ("leafA.p0".into(), NodeType::LeafPort, "leafA"),
            ("leafA.p1".into(), NodeType::LeafPort, "leafA"),
            ("leafA.p2".into(), NodeType::LeafPort, "leafA"),
            ("leafB.p0".into(), NodeType::LeafPort, "leafB"),
            ("leafB.p1".into(), NodeType::LeafPort, "leafB"),
            ("leafB.p2".into(), NodeType::LeafPort, "leafB"),
        ],
        crossbars: vec!["leafA", "leafB"],
        cables,
        scope,
    })
}

fn isolated() -> ReachabilityScopeContract {
    ReachabilityScopeContract::Domains(vec![domain(&[N0, N1]), domain(&[M0, M1])])
}

fn crossed() -> ReachabilityScopeContract {
    ReachabilityScopeContract::Domains(vec![domain(&[N0, M0]), domain(&[N1, M1])])
}

/// The descriptors that name the two declared domains of the two-hall graphs.
fn named_domains() -> DomainDescriptors {
    let nic = || std::iter::once(MemberKind::Nic).collect();
    let both: Vec<String> = vec!["blue".into(), "green".into()];
    DomainDescriptors::declared([
        ("blue".to_string(), nic(), vec![N0.into(), N1.into()]),
        ("green".to_string(), nic(), vec![M0.into(), M1.into()]),
    ])
    .with_accepted_isolation([("shared-plane-contract".to_string(), both)])
}

/// A leaf with ports of two adjacency degrees: one cabled by one strand, one by two.
fn uneven_degree() -> (tempfile::TempDir, FabricGraph) {
    build(Spec {
        devices: vec![
            Device {
                name: "leaf",
                kind: HierarchyKind::Switch,
                tier: true,
            },
            Device {
                name: "spine",
                kind: HierarchyKind::Switch,
                tier: true,
            },
        ],
        vertices: vec![
            ("leaf.p0".into(), NodeType::LeafPort, "leaf"),
            ("leaf.p1".into(), NodeType::LeafPort, "leaf"),
            ("spine.q0".into(), NodeType::LeafPort, "spine"),
            ("spine.q1".into(), NodeType::LeafPort, "spine"),
        ],
        crossbars: vec![],
        cables: vec![
            ("leaf.p0".into(), "spine.q0".into(), "one".into(), 1),
            ("leaf.p1".into(), "spine.q1".into(), "two".into(), 2),
        ],
        scope: ReachabilityScopeContract::Global,
    })
}

/// A host-less pair of switches joined by `cables` cables, under the global contract.
fn nicless(cables: usize) -> (tempfile::TempDir, FabricGraph) {
    build(Spec {
        devices: vec![
            Device {
                name: "a",
                kind: HierarchyKind::Switch,
                tier: true,
            },
            Device {
                name: "b",
                kind: HierarchyKind::Switch,
                tier: true,
            },
        ],
        vertices: vec![
            ("a.p0".into(), NodeType::LeafPort, "a"),
            ("a.p1".into(), NodeType::LeafPort, "a"),
            ("b.p0".into(), NodeType::LeafPort, "b"),
            ("b.p1".into(), NodeType::LeafPort, "b"),
        ],
        crossbars: vec!["a", "b"],
        cables: (0..cables)
            .map(|index| {
                (
                    format!("a.p{index}"),
                    format!("b.p{index}"),
                    format!("a-b-{index}"),
                    1,
                )
            })
            .collect(),
        scope: ReachabilityScopeContract::Global,
    })
}

/// A chain of `count` switches with one host each, under the global contract, and a host-less
/// switch hanging off the first by one cable.
fn chain(count: usize, tiered: bool) -> (tempfile::TempDir, FabricGraph) {
    let names: Vec<&'static str> = (0..count)
        .map(|index| &*Box::leak(format!("s{index:02}").into_boxed_str()))
        .collect();
    let hosts: Vec<&'static str> = (0..count)
        .map(|index| &*Box::leak(format!("h{index:02}").into_boxed_str()))
        .collect();
    let mut devices: Vec<Device> = names
        .iter()
        .map(|name| Device {
            name,
            kind: HierarchyKind::Switch,
            tier: tiered,
        })
        .collect();
    devices.push(Device {
        name: "zz",
        kind: HierarchyKind::Switch,
        tier: tiered,
    });
    devices.extend(hosts.iter().map(|name| Device {
        name,
        kind: HierarchyKind::Compute,
        tier: false,
    }));
    let mut vertices = Vec::new();
    for switch in names.iter().copied().chain(["zz"]) {
        for port in ["up", "down", "host", "dangle"] {
            let port_type = if tiered {
                NodeType::LeafPort
            } else {
                NodeType::GenericPort
            };
            vertices.push((format!("{switch}.{port}"), port_type, switch));
        }
    }
    for host in &hosts {
        vertices.push((format!("{host}.nic"), NodeType::ComputeNic, *host));
    }
    let mut cables = Vec::new();
    for index in 0..count - 1 {
        cables.push((
            format!("s{index:02}.up"),
            format!("s{:02}.down", index + 1),
            format!("chain-{index:02}"),
            1,
        ));
    }
    for index in 0..count {
        cables.push((
            format!("h{index:02}.nic"),
            format!("s{index:02}.host"),
            format!("att-{index:02}"),
            1,
        ));
    }
    cables.push(("s00.dangle".into(), "zz.down".into(), "zz-dangle".into(), 1));
    build(Spec {
        devices,
        vertices,
        crossbars: names.iter().copied().chain(["zz"]).collect(),
        cables,
        scope: ReachabilityScopeContract::Global,
    })
}

#[test]
fn hand_built_graphs_word_every_outcome_from_the_summaries() {
    let mut seen = Seen::default();
    let plain = DomainDescriptors::default();
    let cases: Vec<(&str, (tempfile::TempDir, FabricGraph), DomainDescriptors)> = vec![
        (
            "isolated domains",
            two_halls(isolated(), false),
            plain.clone(),
        ),
        (
            "named isolated domains",
            two_halls(isolated(), false),
            named_domains(),
        ),
        (
            "crossed domains, halls apart",
            two_halls(crossed(), false),
            plain.clone(),
        ),
        (
            "crossed domains, halls cabled",
            two_halls(crossed(), true),
            plain.clone(),
        ),
        (
            "isolated domains, halls cabled (a short)",
            two_halls(isolated(), true),
            plain.clone(),
        ),
        (
            "isolated domains, halls cabled, accepted short",
            two_halls(isolated(), true),
            named_domains(),
        ),
        (
            "global contract, halls apart",
            two_halls(ReachabilityScopeContract::Global, false),
            plain.clone(),
        ),
        (
            "global contract, halls cabled",
            two_halls(ReachabilityScopeContract::Global, true),
            plain.clone(),
        ),
        ("uneven degree", uneven_degree(), plain.clone()),
        ("switches only, cabled", nicless(1), plain.clone()),
        ("switches only, apart", nicless(0), plain.clone()),
        ("chain of twelve, no tiers", chain(12, false), plain.clone()),
        (
            "chain of three",
            chain(3, true),
            DomainDescriptors::inferred(),
        ),
    ];
    for (name, (_directory, graph), descriptors) in &cases {
        graph_rows(name, graph, descriptors, &mut seen);
    }
    for (row, passed, severity) in [
        ("graph.full_mesh_reachability", true, "Info"),
        ("graph.full_mesh_reachability", false, "Error"),
        ("graph.fabric_only_reachability", true, "Info"),
        ("graph.fabric_only_reachability", false, "Error"),
        ("graph.no_partitions", true, "Info"),
        ("graph.no_partitions", false, "Warning"),
        ("graph.no_partitions", false, "Error"),
        ("graph.no_bridges", true, "Info"),
        ("graph.no_bridges", false, "Info"),
        ("graph.no_bridges", false, "Warning"),
        ("graph.uniform_degree", true, "Info"),
        ("graph.uniform_degree", false, "Warning"),
    ] {
        assert!(
            seen.has(row, passed, severity),
            "no hand-built graph makes {row} (passed {passed}, {severity}); seen: {:?}",
            seen.0
        );
    }
}

// ----------------------------------------------------------------------------
// Hand-built models: cable reach and rack placement
// ----------------------------------------------------------------------------

fn connector(key: &str, port: &str, length_m: f64, x: Option<f64>) -> fabric_model::ConnectorDef {
    fabric_model::ConnectorDef {
        authored_cable_id: None,
        id: fabric_model::connector_id::ConnectorId::parse(&format!("{key}/{port}")),
        connector_type: "Mpo8".to_string(),
        bind_port: Some(port.to_string()),
        parent: None,
        parent_index: None,
        position: x.map(|x| fabric_model::PositionDef { x, y: 0.0, z: 0.0 }),
        mate_key: Some(key.to_string()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(length_m),
        part: None,
        medium: Some(fabric_model::CableMedium::Fiber),
    }
}

fn with_cable(name: &str, length_m: f64, span_m: Option<f64>) -> FabricDef {
    let mut fabric = FabricDef::new(name);
    fabric.connectors = vec![
        connector("pinned", "x/p0", length_m, span_m.map(|_| 0.0)),
        connector("pinned", "y/p0", length_m, span_m),
    ];
    fabric
}

fn node(
    path: &str,
    parent: Option<&str>,
    kind: fabric_model::schema::NodeKind,
    order: u32,
) -> fabric_model::GraphHierarchyNodeDef {
    fabric_model::GraphHierarchyNodeDef {
        local_id: path.rsplit('/').next().unwrap().into(),
        path: path.into(),
        parent_path: parent.map(Into::into),
        kind,
        logical_plane_ordinal: None,
        sibling_order: order,
        traversal_order: order,
    }
}

#[test]
fn hand_built_models_word_their_rows_from_the_summaries() {
    let mut seen = Seen::default();

    // Cable reach: an exact span within stock (pass), a span beyond it, a cable no one can
    // place (info: nothing is placed), logical connections without cables, no cables at all.
    model_rows(
        "exact span within stock",
        &with_cable("exact", 3.0, Some(3.0)),
        &mut seen,
    );
    model_rows(
        "exact span beyond stock",
        &with_cable("beyond", 2.0, Some(3.0)),
        &mut seen,
    );
    let unplaced = with_cable("unplaced", 20.0, None);
    model_rows("unplaced cable, no racks", &unplaced, &mut seen);
    let mut unplaced_with_rack = unplaced.clone();
    unplaced_with_rack.graph_hierarchy =
        vec![node("rack0", None, fabric_model::schema::NodeKind::Rack, 0)];
    model_rows("unplaced cable, a rack", &unplaced_with_rack, &mut seen);
    let mut logical = FabricDef::new("logical-only");
    logical.connections.push(fabric_model::ConnectionDef {
        src_path: "a/p0".into(),
        dst_path: "b/p0".into(),
        positions: 2,
        length_nm: fabric_model::Length::from_cm(100),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: fabric_model::CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    model_rows("logical connections only", &logical, &mut seen);
    model_rows("nothing", &FabricDef::new("empty"), &mut seen);

    // Over the budget: more than 200,000 connector ends.
    let mut huge = FabricDef::new("huge");
    huge.connectors = (0..200_002)
        .map(|index| {
            connector(
                &format!("k{}", index / 2),
                &format!("x/p{index}"),
                1.0,
                None,
            )
        })
        .collect();
    model_rows("over the cable budget", &huge, &mut seen);

    // Placement: twelve devices, one placed.
    let reference = compile(&root().join("examples/designs/rack-to-chip/design.v")).unwrap();
    model_rows("rack-to-chip (partly placed)", &reference, &mut seen);
    let placement = reference
        .device_rack_placements
        .values()
        .next()
        .unwrap()
        .clone();
    let mut partly = FabricDef::new("partly-placed");
    partly.graph_hierarchy = (0..13)
        .map(|index| {
            node(
                &format!("sw{index:02}"),
                None,
                fabric_model::schema::NodeKind::Switch,
                index,
            )
        })
        .collect();
    partly
        .device_rack_placements
        .insert("sw00".to_string(), placement);
    model_rows("one of thirteen placed", &partly, &mut seen);
    let mut inside = partly.clone();
    inside.graph_hierarchy.insert(
        0,
        node("rack9", None, fabric_model::schema::NodeKind::Rack, 99),
    );
    inside.graph_hierarchy[3].parent_path = Some("rack9".into());
    model_rows("an unplaced device inside a rack", &inside, &mut seen);

    for (row, passed, severity) in [
        ("verify.CableLengthFeasibility", true, "Info"),
        ("verify.CableLengthFeasibility", false, "Warning"),
        ("verify.CableLengthFeasibility", false, "Info"),
        ("verify.RackPlacementCoverage", false, "Warning"),
    ] {
        assert!(
            seen.has(row, passed, severity),
            "no hand-built model makes {row} (passed {passed}, {severity}); seen: {:?}",
            seen.0
        );
    }
}

// ----------------------------------------------------------------------------
// The reduced 2GW
// ----------------------------------------------------------------------------

/// The 2GW fixture staged with its dimensions.
fn stage_2gw(
    halls: u64,
    floors: u64,
    spine_halls: u64,
    rows: u64,
    racks: u64,
) -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({
        "HALLS": halls, "FLOORS": floors, "SPINE_HALLS": spine_halls,
        "ROWS_PER_HALL": rows, "RACKS_PER_ROW": racks,
    });
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 1800,
        "resolution_seconds": 1800,
        "constraint_commands": 50000000,
        "constraint_memory_bytes": 34359738368u64
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

#[test]
fn the_reduced_2gw_words_its_six_rows_from_the_summaries_and_matches_the_design_column() {
    // 2 halls x 1 floor, 1 spine hall, 2 rows per hall, 2 racks per row.
    let (halls, floors, spine_halls, rows, racks) = (2u64, 1u64, 1u64, 2u64, 2u64);
    let dir = stage_2gw(halls, floors, spine_halls, rows, racks);
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.json"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("the reduced 2GW compiles: {error:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let descriptors = DomainDescriptors::from_fabric(&fabric);
    let (_directory, graph) = lower(&fabric);
    let mut seen = Seen::default();
    graph_rows(
        "hyperscale-2gw 2 halls 2x2",
        &graph,
        &descriptors,
        &mut seen,
    );
    model_rows("hyperscale-2gw 2 halls 2x2", &fabric, &mut seen);

    // The figures of the design's column "2 halls 2x2", as formulas of the dimensions.
    let planes = 32u64; // the fixture's planes: one declared domain each
    let nodes_per_rack = 18u64; // README: 18 nodes per node rack
    let node_racks = halls * rows * racks; // 2 * 2 * 2 = 8
    let members_per_domain = node_racks * nodes_per_rack; // 8 * 18 = 144 NICs per plane
    let islands = node_racks * nodes_per_rack; // 18 NVLink nets per node rack = 144
    let components = planes + islands; // 32 + 144 = 176
    let node_lane_links = planes * members_per_domain; // 32 * 144 = 4,608 attachment bridges
    let row_pairs = halls * rows / 2; // row pairs: 2
    let spine_trunks = 90 * planes * row_pairs; // 90 * 32 * 2 = 5,760 shared segments
    assert_eq!(
        (
            planes,
            members_per_domain,
            components,
            node_lane_links,
            spine_trunks
        ),
        (32, 144, 176, 4_608, 5_760)
    );
    let _ = (floors, spine_halls);

    // graph.full_mesh_reachability and graph.fabric_only_reachability: pass, 32 declared domains,
    // 144 NICs each.
    for summary in [
        summarize_full_mesh_reachability(&graph, &descriptors),
        summarize_fabric_only_reachability(&graph, &descriptors),
    ] {
        let ReachabilityOutcome::Reachable(pass) = &summary.outcome else {
            panic!("{summary:?}");
        };
        assert!(!pass.global);
        assert_eq!(pass.assessed_total as u64, planes);
        assert_eq!(pass.alone_total, 0);
        assert!(pass
            .assessed_sample
            .iter()
            .all(|domain| domain.count as u64 == members_per_domain));
        assert!(word_reachability(&summary).passed);
    }

    // graph.no_partitions: warning, mismatch; 176 components, sizes 145 (islands) and one size
    // for the 32 fabric components.
    let summary = summarize_no_partitions(&graph, &descriptors);
    let PartitionSummary::Mismatch {
        num_components,
        component_sizes,
        declared_domains,
        components_without_endpoints_or_switches,
        global,
        ..
    } = &summary
    else {
        panic!("{summary:?}");
    };
    assert!(!global);
    assert_eq!(*num_components as u64, components);
    assert_eq!(*declared_domains as u64, planes);
    assert_eq!(*components_without_endpoints_or_switches, 0);
    assert_eq!(component_sizes.len() as u64, components);
    let islands_seen = component_sizes.iter().filter(|&&size| size == 145).count() as u64;
    assert_eq!(islands_seen, islands); // 72 GPU ports + 72 switch ports + 1 hub
    let fabric_sizes: BTreeSet<u64> = component_sizes
        .iter()
        .copied()
        .filter(|&size| size != 145)
        .collect();
    assert_eq!(
        fabric_sizes.len(),
        1,
        "one size for the 32 fabric components"
    );
    let row = word_no_partitions(&summary);
    assert!(!row.passed);
    assert_eq!(row.details.as_ref().unwrap()["scope_alignment"], "mismatch");

    // graph.no_bridges: info; 0 fabric bridges, 4,608 attachment bridges, 5,760 shared segments.
    let summary = summarize_no_bridges(&graph, &descriptors);
    let BridgeSummary::Assessed(facts) = &summary else {
        panic!("{summary:?}");
    };
    assert_eq!(facts.fabric_total, 0);
    assert_eq!(facts.attachment_total as u64, node_lane_links);
    assert_eq!(facts.shared_risk_segments as u64, spine_trunks);
    assert!(facts.power.is_none());
    let row = word_no_bridges(&summary);
    assert!(!row.passed);
    assert_eq!(row.severity, fabric_validate::CheckSeverity::Info);

    // graph.uniform_degree: pass.
    assert_eq!(
        summarize_uniform_degree(&graph),
        DegreeSummary::Tiers {
            non_uniform: Vec::new()
        }
    );

    // verify.CableLengthFeasibility: warning, "0 assessed ... 5760 unassessed", the cable
    // count equal to the shared segments.
    let summary = summarize_cable_length_feasibility(&fabric);
    let CableReachSummary::Assessed(facts) = &summary else {
        panic!("{summary:?}");
    };
    assert_eq!(facts.assessed, 0);
    assert_eq!(facts.unassessed, spine_trunks);
    assert_eq!(facts.physical_cable_count as u64, spine_trunks);
    let row = word_cable_length_feasibility(&summary);
    assert!(
        row.message
            .starts_with(&format!("modeled cable reach: 0 assessed, 0 under stock length, 0 with contradictory geometry, {spine_trunks} unassessed")),
        "{}",
        row.message
    );
    assert_eq!(row.severity, fabric_validate::CheckSeverity::Warning);

    // verify.RackPlacementCoverage: no row.
    assert!(word_rack_placement_coverage(&summarize_rack_placement_coverage(&fabric)).is_none());
}

// ----------------------------------------------------------------------------
// Which fields feed which part of the row
// ----------------------------------------------------------------------------

/// Change one field of a summary and word both: a message field changes the message, a details
/// field changes the details and leaves the message alone.
fn feeds<S: Clone>(
    word: impl Fn(&S) -> CheckResult,
    base: &S,
    message_field: impl Fn(&mut S),
    details_field: impl Fn(&mut S),
) {
    let before = word(base);
    let mut changed = base.clone();
    message_field(&mut changed);
    assert_ne!(word(&changed).message, before.message, "a message field");
    let mut changed = base.clone();
    details_field(&mut changed);
    let after = word(&changed);
    assert_eq!(
        after.message, before.message,
        "a details field is not in the message"
    );
    assert_ne!(after.details, before.details, "a details field");
}

fn nics(count: usize) -> DomainFacts {
    DomainFacts {
        name: Some("blue".into()),
        members: "NICs".into(),
        count,
    }
}

#[test]
fn the_documented_fields_feed_the_documented_parts_of_the_row() {
    // Reachability: the failing summary words everything from its fields alone.
    let reach = ReachabilitySummary {
        row: ReachabilityRow::FullMesh,
        outcome: ReachabilityOutcome::FullMeshUnreachable(FullMeshUnreachable {
            origin: SummaryOrigin::Authored,
            global: false,
            domain_count: 2,
            unreachable_count: 4,
            affected_compute_vertices: 4,
            total_compute: 8,
            failing_members: vec!["NICs".into()],
            sample: vec![FullMeshWitness {
                domain: 0,
                source_path: Some("a".into()),
                unreachable_path: Some("b".into()),
            }],
            cut: None,
        }),
    };
    let set = |apply: fn(&mut FullMeshUnreachable)| {
        move |summary: &mut ReachabilitySummary| {
            if let ReachabilityOutcome::FullMeshUnreachable(failure) = &mut summary.outcome {
                apply(failure);
            }
        }
    };
    feeds(
        word_reachability,
        &reach,
        set(|failure| failure.unreachable_count += 1),
        set(|failure| failure.total_compute += 1),
    );
    let pass = ReachabilitySummary {
        row: ReachabilityRow::FabricOnly,
        outcome: ReachabilityOutcome::Reachable(ReachablePass {
            global: false,
            origin: SummaryOrigin::Authored,
            global_endpoints: None,
            assessed_total: 1,
            assessed_sample: vec![nics(4)],
            alone_total: 0,
            alone_members: None,
            alone_sample_paths: Vec::new(),
            other_domains_total: 0,
            other_domains_sample: Vec::new(),
        }),
    };
    let message = word_reachability(&pass).message;
    assert!(message.contains("blue: 4 NICs"), "{message}");

    // Partitions.
    let partitions = PartitionSummary::Aligned {
        num_components: 2,
        component_sizes: vec![3, 4],
        declared_domains: 2,
        origin: SummaryOrigin::Authored,
        named_sample: Vec::new(),
        alone_domains: 0,
        components_without_endpoints_or_switches: 0,
    };
    feeds(
        word_no_partitions,
        &partitions,
        |summary| {
            if let PartitionSummary::Aligned { alone_domains, .. } = summary {
                *alone_domains = 1;
            }
        },
        |summary| {
            if let PartitionSummary::Aligned {
                component_sizes, ..
            } = summary
            {
                component_sizes[0] = 5;
            }
        },
    );

    // Bridges.
    let bridges = BridgeSummary::Assessed(BridgeFacts {
        hints: Vec::new(),
        fabric_total: 2,
        losing_total: 0,
        attachment_total: 0,
        harmless_total: 2,
        fabric_sample: vec!["x".into(), "y".into()],
        fabric_sample_lost_pairs: vec![0, 0],
        attachment_sample: Vec::new(),
        shared_risk_segments: 0,
        degraded_total: 0,
        degraded_sample: Vec::new(),
        degraded_sample_pairs: Vec::new(),
        degraded_contracts: Vec::new(),
        degraded_max_pairs: 0,
        critical_judged: 0,
        unjudged: 0,
        power: None,
    });
    feeds(
        word_no_bridges,
        &bridges,
        |summary| {
            if let BridgeSummary::Assessed(facts) = summary {
                facts.harmless_total = 1;
            }
        },
        |summary| {
            if let BridgeSummary::Assessed(facts) = summary {
                facts.fabric_sample[0] = "z".into();
            }
        },
    );

    // Degree.
    let degree = DegreeSummary::Tiers {
        non_uniform: vec![TierDegrees {
            tier: "leaf".into(),
            ordinal: 0,
            cabled_ports: 3,
            distribution: vec![
                DegreeCount {
                    degree: 2,
                    count: 1,
                    sample_ports: vec!["p0".into()],
                },
                DegreeCount {
                    degree: 3,
                    count: 2,
                    sample_ports: vec!["p1".into(), "p2".into()],
                },
            ],
        }],
    };
    feeds(
        word_uniform_degree,
        &degree,
        |summary| {
            if let DegreeSummary::Tiers { non_uniform } = summary {
                non_uniform[0].tier = "spine".into();
            }
        },
        |summary| {
            if let DegreeSummary::Tiers { non_uniform } = summary {
                non_uniform[0].ordinal = 7;
            }
        },
    );

    // Cable reach.
    let cables = CableReachSummary::Assessed(CableReachFacts {
        physical_cable_count: 2,
        assembly_cable_count: 0,
        assessed: 1,
        under_reach: 0,
        unassessed: 1,
        exact_position_assessed: 1,
        rack_envelope_under_reach: 0,
        rack_envelope_bounded: 0,
        unknown_stock: 0,
        unknown_geometry: 1,
        contradicted_geometry: 0,
        first_contradicted: None,
        first_under_reach: None,
        first_unassessed: Some("first cable 'x' has stock 1 m".into()),
        any_located: true,
        no_racks: false,
        has_connections: false,
        single_mate_key: None,
    });
    feeds(
        word_cable_length_feasibility,
        &cables,
        |summary| {
            if let CableReachSummary::Assessed(facts) = summary {
                facts.assessed = 5;
            }
        },
        |summary| {
            if let CableReachSummary::Assessed(facts) = summary {
                facts.unknown_geometry = 5;
            }
        },
    );

    // Placement: the message lists ten unplaced devices, the details a hundred.
    let placement = PlacementCoverageSummary {
        placed: 1,
        unplaced_total: 11,
        unplaced_sample: (0..11)
            .map(|index| UnplacedDevice {
                path: format!("d{index}"),
                rack: None,
            })
            .collect(),
    };
    feeds(
        |summary| word_rack_placement_coverage(summary).unwrap(),
        &placement,
        |summary| summary.unplaced_sample[0].path = "other".into(),
        |summary| summary.unplaced_sample[10].rack = Some("rack".into()),
    );
}
