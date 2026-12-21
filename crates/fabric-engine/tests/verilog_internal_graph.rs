#![cfg(feature = "verilog")]
//! RT-ARCH-799 slice G2a: the internal topology is part of the one graph.
//!
//! Boards, packages, dies and the links between them are hierarchy nodes, vertices and edges of
//! the same GraphIR as the fabric, so `trace`, failure analysis and reachability do not stop at
//! the device face. The fixtures are illustrative parts, not vendor facts.
use fabric_analysis::{trace::TraceError, trace_between_paths};
use fabric_graph::{
    EdgeRelation, EdgeSink, FabricGraph, FailureSet, GraphBuilder, HierarchyKind, NodeType,
    TopologyMetadata,
};
use serde_json::{json, Value};
use std::fs;

fn source() -> Value {
    json!({"title": "Illustrative internal graph fixture", "reference": "fixture", "revision": "1"})
}

fn interface(terminal: &str) -> Value {
    json!({"direction": "inout", "granularity": "link",
           "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
}

fn modes() -> Value {
    json!([
        {"id": "e", "protocol": "electrical"},
        {"id": "eth100", "protocol": "ethernet",
         "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}
    ])
}

fn rack_units() -> Value {
    json!({"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}})
}

/// A part with the given terminals `(id, modes)`, one interface per terminal.
fn part(id: &str, kind: &str, terminals: &[(&str, &[&str])]) -> Value {
    let interfaces: serde_json::Map<String, Value> = terminals
        .iter()
        .map(|(t, _)| ((*t).to_string(), interface(t)))
        .collect();
    let device = matches!(kind, "computer" | "switch");
    let terminals: Vec<Value> = terminals
        .iter()
        .enumerate()
        .map(|(index, (t, m))| {
            let mut terminal = json!({"id": t, "modes": m});
            if device {
                terminal["logical_index"] = json!(index);
            }
            if m.contains(&"eth100") {
                terminal["connector"] = json!("LcDuplex");
            }
            terminal
        })
        .collect();
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": interfaces, "terminals": terminals, "modes": modes(), "facts": {}})
}

fn exported(mut spec: Value, terminal: usize, instance: &[&str], interface: &str) -> Value {
    spec["terminals"][terminal]["export"] =
        json!({"instance": instance, "interface": interface, "bit": 0});
    spec
}

/// A two-terminal trace carrying `mode` between its terminals `a` and `b`.
fn trace(id: &str, mode: &str) -> Value {
    let mut spec = part(id, "internal_link", &[("a", &[mode]), ("b", &[mode])]);
    spec["internal_link"] = json!({"protocol": if mode == "e" { "electrical" } else { "ethernet" },
                                   "mode": mode, "topology": "point_to_point",
                                   "bidirectional": true});
    spec
}

fn fiber(id: &str) -> Value {
    let mut spec = part(id, "cable", &[("a", &["eth100"]), ("b", &["eth100"])]);
    spec["cable"] = json!({"fiber_strands": {"literal": 2}, "medium": "fiber",
                           "positions": {"literal": 2}});
    spec["facts"] = json!({"length": {"value": {"literal": 1000}, "unit": "millimeters"}});
    spec
}

fn switch(id: &str) -> Value {
    let mut spec = part(id, "switch", &[("q", &["eth100"])]);
    spec["switch_tier"] = json!("leaf");
    spec["facts"] = rack_units();
    spec
}

fn container(id: &str, kind: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
}

#[derive(Debug)]
struct InternalGraphModel {
    fabric: fabric_model::FabricDef,
}

fn compile(components: Vec<Value>, design: &str) -> anyhow::Result<InternalGraphModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1", "components": components});
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
        .expect("fixture specifications must load");
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), design).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    let archive = tempfile::tempdir()?;
    physical::build_archive_with(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(InternalGraphModel {
        fabric: stored.fabric()?,
    })
}

/// Lower a compiled model into GraphIR and open it, as `build` does.
fn graph_of(fabric: &fabric_model::FabricDef) -> (tempfile::TempDir, FabricGraph) {
    let dir = tempfile::tempdir().unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

/// A computer carrying a board, the board a NIC and a package, the package a die. A bond joins the
/// die pad to the package ball inside the package, and a board trace joins the ball to the NIC's
/// cage terminal, which the computer exports as its port. A cable joins that port to a switch.
const COMPUTER_TO_SWITCH: &str = r#"
(* blackbox, rt_spec = "fx.die.v1" *) module die(inout wire pad); endmodule
(* blackbox, rt_spec = "fx.nic.v1" *) module nic(inout wire eth); endmodule
(* blackbox, rt_spec = "fx.bond.v1" *) module bond(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "fx.package.v1" *)
module package_(inout wire ball);
    wire pad;
    die d(.pad(pad));
    bond k(.a(pad), .b(ball));
endmodule
(* rt_spec = "fx.board.v1" *)
module board(inout wire u);
    wire ball;
    nic n(.eth(u));
    package_ p(.ball(ball));
    trace tr(.a(ball), .b(u));
endmodule
(* rt_spec = "fx.host.v1" *)
module host(inout wire u);
    board b(.u(u));
endmodule
module design;
    wire x, y;
    host h(.u(x));
    sw s(.q(y));
    fiber cable(.a(x), .b(y));
endmodule
"#;

fn computer_to_switch_specs() -> Vec<Value> {
    let mut host = part("fx.host.v1", "computer", &[("u", &["eth100"])]);
    host["terminals"][0]["export"] = json!({"instance": ["b"], "interface": "u", "bit": 0});
    host["facts"] = rack_units();
    let board = exported(
        part("fx.board.v1", "board", &[("u", &["eth100"])]),
        0,
        &["n"],
        "eth",
    );
    vec![
        host,
        board,
        part("fx.nic.v1", "nic", &[("eth", &["eth100"])]),
        part(
            "fx.package.v1",
            "cpu_package",
            &[("ball", &["e", "eth100"])],
        ),
        part("fx.die.v1", "die", &[("pad", &["e"])]),
        trace("fx.bond.v1", "e"),
        trace("fx.trace.v1", "eth100"),
        switch("fx.switch.v1"),
        fiber("fx.fiber.v1"),
    ]
}

fn computer_to_switch() -> fabric_model::FabricDef {
    compile(computer_to_switch_specs(), COMPUTER_TO_SWITCH)
        .unwrap_or_else(|error| panic!("{error:#}"))
        .fabric
}

fn kinds(graph: &FabricGraph, prefix: &str) -> Vec<(String, String)> {
    let mut nodes: Vec<_> = graph
        .hierarchy_nodes()
        .unwrap()
        .filter(|node| node.label().starts_with(prefix))
        .map(|node| (node.label().to_string(), node.kind_name().to_string()))
        .collect();
    nodes.sort();
    nodes
}

fn hop_paths(trace: &fabric_analysis::trace::FiberTrace) -> Vec<(String, String)> {
    trace
        .segments
        .iter()
        .map(|s| (s.from.path.clone(), s.to.path.clone()))
        .collect()
}

#[test]
fn the_internal_topology_is_nodes_vertices_and_edges_of_the_one_graph() {
    let fabric = computer_to_switch();
    let (_dir, graph) = graph_of(&fabric);

    // Every component with terminals is a node named after its kind, parented by the physical
    // chain up to its owner, the computer.
    assert_eq!(
        kinds(&graph, "h"),
        [
            ("h", "compute"),
            ("h/b", "board"),
            ("h/b/n", "nic"),
            ("h/b/p", "cpu_package"),
            ("h/b/p/d", "die"),
            ("h/b/p/k", "internal_link"),
            ("h/b/tr", "internal_link"),
        ]
        .map(|(path, kind)| (path.to_string(), kind.to_string()))
    );
    let parent = |label: &str| {
        graph
            .hierarchy_nodes()
            .unwrap()
            .find(|node| node.label() == label)
            .and_then(|node| node.parent())
            .map(|node| node.label().to_string())
    };
    assert_eq!(parent("h/b/p/d").as_deref(), Some("h/b/p"));
    assert_eq!(parent("h/b/p/k").as_deref(), Some("h/b/p"));
    assert_eq!(parent("h/b/p").as_deref(), Some("h/b"));
    assert_eq!(parent("h/b/n").as_deref(), Some("h/b"));
    assert_eq!(parent("h/b").as_deref(), Some("h"));

    // The NIC's cage terminal is the computer's port: one vertex, not two.
    let port = graph.vertex_by_path("h/u").expect("the computer's port");
    assert_eq!(port.node_type(), NodeType::ComputeNic);
    assert!(graph.vertex_by_path("h/b/n/eth").is_none());

    // Every other terminal that a link ends is a `terminal` vertex owned by its component, and a
    // bond or trace owns the `net` hub its terminals forward to.
    for terminal in [
        "h/b/u",
        "h/b/p/ball",
        "h/b/p/d/pad",
        "h/b/p/k/a",
        "h/b/p/k/b",
        "h/b/tr/a",
        "h/b/tr/b",
    ] {
        let vertex = graph.vertex_by_path(terminal).expect(terminal);
        assert_eq!(vertex.kind_name(), "terminal", "{terminal}");
        assert!(!vertex.kind_flags().endpoint && !vertex.kind_flags().forwarding_hub);
        assert_eq!(
            vertex.parent_device().unwrap().label(),
            terminal.rsplit_once('/').unwrap().0,
            "{terminal}"
        );
    }
    for net in ["h/b/p/k#net", "h/b/tr#net"] {
        let hub = graph.vertex_by_path(net).expect(net);
        assert_eq!(hub.kind_name(), "net");
        assert!(hub.kind_flags().forwarding_hub);
    }

    // Links are `InternalLink` edges owned by the computer; a net's terminals forward to its hub.
    let mut links = Vec::new();
    let mut forwards = Vec::new();
    for edge in graph.edges() {
        let (a, b) = edge.endpoints().unwrap();
        match edge.relation() {
            EdgeRelation::InternalLink { owner, identity } => {
                assert_eq!(graph.hierarchy_node(owner).unwrap().unwrap().label(), "h");
                links.push((a.path().to_string(), b.path().to_string(), identity));
            }
            EdgeRelation::InternalForwarding { .. } => {
                forwards.push((a.path().to_string(), b.path().to_string()));
            }
            EdgeRelation::PhysicalCable => {}
        }
    }
    links.sort();
    let ends: Vec<_> = links
        .iter()
        .map(|(a, b, _)| (a.as_str(), b.as_str()))
        .collect();
    assert_eq!(links.len(), 5, "{links:?}");
    for expected in [
        ("h/b/u", "h/u"),
        ("h/b/p/d/pad", "h/b/p/k/a"),
        ("h/b/p/k/b", "h/b/p/ball"),
        ("h/b/p/ball", "h/b/tr/a"),
        ("h/b/tr/b", "h/u"),
    ] {
        assert!(
            ends.contains(&expected) || ends.contains(&(expected.1, expected.0)),
            "missing {expected:?} in {ends:?}"
        );
    }
    assert!(links
        .iter()
        .all(|(_, _, identity)| identity.starts_with("h/b/")));
    assert_eq!(forwards.len(), 4, "{forwards:?}");
}

#[test]
fn a_trace_from_the_die_to_the_switch_lists_every_hop() {
    let fabric = computer_to_switch();
    let (_dir, graph) = graph_of(&fabric);
    let trace =
        trace_between_paths(&graph, "h/b/p/d/pad", "s/q", &FailureSet::new()).expect("a path");
    // die pad, bond, package ball, board trace, the computer's port, cable, switch port
    assert_eq!(
        hop_paths(&trace),
        [
            ("h/b/p/d/pad", "h/b/p/k/a"),
            ("h/b/p/k/a", "h/b/p/k#net"),
            ("h/b/p/k#net", "h/b/p/k/b"),
            ("h/b/p/k/b", "h/b/p/ball"),
            ("h/b/p/ball", "h/b/tr/a"),
            ("h/b/tr/a", "h/b/tr#net"),
            ("h/b/tr#net", "h/b/tr/b"),
            ("h/b/tr/b", "h/u"),
            ("h/u", "s/q"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
    );
    let relations: Vec<_> = trace
        .segments
        .iter()
        .map(|s| match &s.relation {
            EdgeRelation::PhysicalCable => "cable",
            EdgeRelation::InternalForwarding { .. } => "forward",
            EdgeRelation::InternalLink { .. } => "link",
        })
        .collect();
    assert_eq!(
        relations,
        ["link", "forward", "forward", "link", "link", "forward", "forward", "link", "cable"]
    );
    // Internal hops carry no length yet; the cable's length is the only length.
    assert_eq!(trace.cable_length_nm, Some(1_000_000_000));
    assert_eq!(trace.cable_segment_count(), 1);
}

#[test]
fn failing_the_board_trace_or_the_package_disconnects_the_die_from_the_switch() {
    let fabric = computer_to_switch();
    let (_dir, graph) = graph_of(&fabric);
    let reach = |failed: &FailureSet| trace_between_paths(&graph, "h/b/p/d/pad", "s/q", failed);

    let trace_link = graph
        .edges()
        .find(|edge| {
            matches!(edge.relation(), EdgeRelation::InternalLink { .. })
                && edge.endpoints().is_some_and(|(a, b)| {
                    [a.path(), b.path()].contains(&"h/b/p/ball")
                        && [a.path(), b.path()].contains(&"h/b/tr/a")
                })
        })
        .expect("the board link");
    let failed = graph.fail_edges([trace_link.id()]);
    assert!(matches!(reach(&failed), Err(TraceError::NoPath { .. })));

    let package = graph.vertex_by_path("h/b/p/ball").unwrap().id();
    let failed = graph.fail_vertices([package]);
    assert!(matches!(
        reach(&failed),
        Err(TraceError::NoPath { .. }) | Err(TraceError::EndpointFailed { .. })
    ));
    // The fabric still reaches across the cable without the board.
    assert!(trace_between_paths(&graph, "h/u", "s/q", &failed).is_ok());
}

/// There is one adjacency. Every analysis (components, bridges, failure simulation, reachability,
/// trace) walks the same edges, so the board trace at a computer's port is a neighbor of the port
/// like the cable is, and the whole chain from the die to the switch is one connected component.
#[test]
fn every_analysis_walks_the_one_adjacency() {
    let fabric = computer_to_switch();
    let (_dir, graph) = graph_of(&fabric);
    let port = graph.vertex_by_path("h/u").unwrap().index();
    let switch = graph.vertex_by_path("s/q").unwrap().index();
    let pad = graph.vertex_by_path("h/b/p/d/pad").unwrap().index();
    let trace_end = graph.vertex_by_path("h/b/tr/b").unwrap().index();
    let board_face = graph.vertex_by_path("h/b/u").unwrap().index();
    // The computer's port has the cable (two strands), the board trace and the board's face.
    let mut neighbors = graph.neighbors(port).to_vec();
    neighbors.sort_unstable();
    let mut expected = vec![switch, switch, trace_end, board_face];
    expected.sort_unstable();
    assert_eq!(neighbors, expected);
    assert_eq!(graph.degree(port), 4);
    assert_eq!(graph.neighbors_with_edges(pad).count(), 1);
    assert_eq!(graph.edges_of(graph.vertex(pad).unwrap().id()).count(), 1);

    // One component from the die to the switch; the board's face is a stub of it.
    let components = fabric_analysis::StaticComponentIndex::build(&graph).unwrap();
    assert_eq!(components.component_count(), 1);
    assert_eq!(components.vertex_count() as u64, graph.num_vertices());
    assert!(fabric_analysis::bfs_reachable(&graph, pad).is_reachable(switch));
}

/// Failure simulation counts the internal vertices and edges like any other. Failing the board
/// trace that joins the package to the NIC's port cuts the die and package off from the port and
/// the switch; failing the package's terminal, a part that does not forward, does the same.
#[test]
fn failing_an_internal_link_or_a_part_terminal_splits_the_components() {
    let fabric = computer_to_switch();
    let (_dir, graph) = graph_of(&fabric);
    let simulator = fabric_analysis::FailureSimulator::new(&graph).unwrap();
    let healthy = simulator.analyze_failure(&FailureSet::new());
    assert_eq!(healthy.original_components, 1);
    assert_eq!(healthy.resulting_components, 1);
    assert!(!healthy.is_significant());

    let trace_link = graph
        .edges()
        .find(|edge| {
            matches!(edge.relation(), EdgeRelation::InternalLink { .. })
                && edge.endpoints().is_some_and(|(a, b)| {
                    [a.path(), b.path()].contains(&"h/b/p/ball")
                        && [a.path(), b.path()].contains(&"h/b/tr/a")
                })
        })
        .expect("the board link");
    let cut = simulator.analyze_failure(&graph.fail_edges([trace_link.id()]));
    assert!(
        cut.causes_partition,
        "the board link separates the package side"
    );
    assert_eq!(cut.resulting_components, 2);
    assert!(cut.lost_pairs > 0);

    let ball = graph.vertex_by_path("h/b/p/ball").unwrap().id();
    let lost = simulator.analyze_failure(&graph.fail_vertices([ball]));
    assert!(
        lost.causes_partition,
        "the package terminal is a vertex of the graph"
    );
    assert!(lost.lost_pairs > 0);

    // The port keeps its cable: the cut does not touch the fabric side.
    let pad = graph.vertex_by_path("h/b/p/d/pad").unwrap().index();
    let port = graph.vertex_by_path("h/u").unwrap().index();
    let switch = graph.vertex_by_path("s/q").unwrap().index();
    let failed = graph.fail_edges([trace_link.id()]);
    assert!(!fabric_analysis::reachability::are_connected(
        &graph, pad, port, &failed
    ));
    assert!(fabric_analysis::reachability::are_connected(
        &graph, port, switch, &failed
    ));
}

/// Cuts count internal links as units like cables, and a bridge is a unit that separates two
/// parts that matter (each holds a reachability endpoint or a switch). The links in the chain
/// behind the computer's port lead to a die that holds neither, so only the cable is a bridge;
/// the chain is still cuttable, and one cut separates the die from the switch.
#[test]
fn cuts_count_the_internal_links_and_bridges_only_separate_what_matters() {
    let fabric = computer_to_switch();
    let (_dir, graph) = graph_of(&fabric);
    let cables = fabric_analysis::CableGraph::new(&graph).unwrap();
    assert!(cables.unit_count() >= 5, "{}", cables.unit_count());
    let bridges = fabric_analysis::cable_bridges(&cables);
    let labels: Vec<_> = bridges.iter().map(|bridge| bridge.label.as_str()).collect();
    assert_eq!(labels, ["cable"], "dead-end internal links are not bridges");
    let die = graph.vertex_by_path("h/b/p/d/pad").unwrap().index();
    let switch = graph.vertex_by_path("s/q").unwrap().index();
    let cut = fabric_analysis::cable_connectivity(&cables, die, switch).unwrap();
    assert_eq!(cut.count, 1);
    assert_eq!(cut.cut.len(), 1);
}

/// A link that separates two switches is a bridge, whatever scale it is at: the trace across a
/// board that joins the two switches it carries.
#[test]
fn a_board_trace_between_two_switches_is_a_bridge() {
    let design = r#"
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire x, y;
    sw left(.q(x));
    sw right(.q(y));
    trace l(.a(x), .b(y));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#;
    let mut electrical_switch = switch("fx.switch.v1");
    electrical_switch["terminals"][0]["modes"] = json!(["e"]);
    electrical_switch["terminals"][0]
        .as_object_mut()
        .unwrap()
        .remove("connector");
    let model = compile(
        vec![
            container("fx.rack.v1", "rack"),
            container("fx.board.v1", "board"),
            electrical_switch,
            trace("fx.trace.v1", "e"),
        ],
        design,
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let (_dir, graph) = graph_of(&model.fabric);
    let cables = fabric_analysis::CableGraph::new(&graph).unwrap();
    let bridges = fabric_analysis::cable_bridges(&cables);
    assert!(!bridges.is_empty());
    assert!(bridges.iter().all(
        |bridge| bridge.kind == fabric_analysis::CableBridgeKind::Fabric
            && bridge.label.starts_with("r/b/")
    ));
}

/// A package that no link ties to the rest is a partition of the one graph: the chain from the
/// die to the package ball is a component of its own, as an unplugged port would be.
#[test]
fn an_unlinked_package_is_a_component_of_its_own() {
    let design = COMPUTER_TO_SWITCH.replace("    trace tr(.a(ball), .b(u));\n", "");
    assert_ne!(design, COMPUTER_TO_SWITCH);
    let fabric = compile(computer_to_switch_specs(), &design)
        .unwrap_or_else(|error| panic!("{error:#}"))
        .fabric;
    let (_dir, graph) = graph_of(&fabric);
    let components = fabric_analysis::StaticComponentIndex::build(&graph).unwrap();
    assert_eq!(components.component_count(), 2);
    let pad = graph.vertex_by_path("h/b/p/d/pad").unwrap().index();
    let port = graph.vertex_by_path("h/u").unwrap().index();
    assert!(!fabric_analysis::bfs_reachable(&graph, pad).is_reachable(port));
}

/// A host with two NICs and a CPU interconnect does not forward between its NICs. A NIC, a
/// package and a die are endpoints for signals: a path enters the NIC's terminal and stops there,
/// and reaches the package only through the board trace that joins them. A trace is a part that
/// forwards, so a path crosses it, and crosses the interconnect between the two packages, but
/// never goes through a package from one terminal to another.
const TWO_NIC_HOST: &str = r#"
(* blackbox, rt_spec = "fx.nic2.v1" *) module nic2(inout wire eth, pcie); endmodule
(* blackbox, rt_spec = "fx.cpu.v1" *) module cpu(inout wire pcie, peer); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.switch2.v1" *) module sw2(inout wire q0, q1); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "fx.board2.v1" *)
module board2(inout wire u0, u1);
    wire n0_pcie, n1_pcie, p0_pcie, p1_pcie, p0_peer, p1_peer;
    nic2 n0(.eth(u0), .pcie(n0_pcie));
    nic2 n1(.eth(u1), .pcie(n1_pcie));
    cpu p0(.pcie(p0_pcie), .peer(p0_peer));
    cpu p1(.pcie(p1_pcie), .peer(p1_peer));
    trace t0(.a(n0_pcie), .b(p0_pcie));
    trace t1(.a(n1_pcie), .b(p1_pcie));
    trace interconnect(.a(p0_peer), .b(p1_peer));
endmodule
(* rt_spec = "fx.host2.v1" *)
module host2(inout wire u0, u1);
    board2 b(.u0(u0), .u1(u1));
endmodule
module design;
    wire x0, x1, y0, y1;
    host2 h(.u0(x0), .u1(x1));
    sw2 s(.q0(y0), .q1(y1));
    fiber c0(.a(x0), .b(y0));
    fiber c1(.a(x1), .b(y1));
endmodule
"#;

fn two_nic_host() -> fabric_model::FabricDef {
    let mut host = part(
        "fx.host2.v1",
        "computer",
        &[("u0", &["eth100"]), ("u1", &["eth100"])],
    );
    host["terminals"][0]["export"] = json!({"instance": ["b"], "interface": "u0", "bit": 0});
    host["terminals"][1]["export"] = json!({"instance": ["b"], "interface": "u1", "bit": 0});
    host["facts"] = rack_units();
    let mut board = part(
        "fx.board2.v1",
        "board",
        &[("u0", &["eth100"]), ("u1", &["eth100"])],
    );
    board["terminals"][0]["export"] = json!({"instance": ["n0"], "interface": "eth", "bit": 0});
    board["terminals"][1]["export"] = json!({"instance": ["n1"], "interface": "eth", "bit": 0});
    let mut switch = part(
        "fx.switch2.v1",
        "switch",
        &[("q0", &["eth100"]), ("q1", &["eth100"])],
    );
    switch["switch_tier"] = json!("leaf");
    switch["facts"] = rack_units();
    compile(
        vec![
            host,
            board,
            part(
                "fx.nic2.v1",
                "nic",
                &[("eth", &["eth100"]), ("pcie", &["e"])],
            ),
            part(
                "fx.cpu.v1",
                "cpu_package",
                &[("pcie", &["e"]), ("peer", &["e"])],
            ),
            trace("fx.trace.v1", "e"),
            switch,
            fiber("fx.fiber.v1"),
        ],
        TWO_NIC_HOST,
    )
    .unwrap_or_else(|error| panic!("{error:#}"))
    .fabric
}

#[test]
fn a_host_with_two_nics_and_a_cpu_interconnect_does_not_forward_between_its_nics() {
    let fabric = two_nic_host();
    let (_dir, graph) = graph_of(&fabric);
    let index = |path: &str| graph.vertex_by_path(path).expect(path).index();
    let (u0, u1) = (index("h/u0"), index("h/u1"));
    let (n0, n1) = (index("h/b/n0/pcie"), index("h/b/n1/pcie"));
    let (p0_pcie, p0_peer) = (index("h/b/p0/pcie"), index("h/b/p0/peer"));
    let (p1_pcie, p1_peer) = (index("h/b/p1/pcie"), index("h/b/p1/peer"));

    // Through the switch the two ports are connected; with the switch's ports failed the only
    // other route would be through the host, and there is none.
    let switch_ports =
        graph.fail_vertices(["s/q0", "s/q1"].map(|path| graph.vertex_by_path(path).unwrap().id()));
    assert!(fabric_analysis::reachability::are_connected(
        &graph,
        u0,
        u1,
        &FailureSet::new()
    ));
    assert!(!fabric_analysis::reachability::are_connected(
        &graph,
        u0,
        u1,
        &switch_ports
    ));
    assert!(matches!(
        trace_between_paths(&graph, "h/u0", "h/u1", &switch_ports),
        Err(TraceError::NoPath { .. })
    ));

    // A path from the first NIC's terminal crosses its board trace and stops at the package's
    // terminal. A package does not join its terminals, so it reaches neither the interconnect
    // nor the second NIC; the interconnect is a trace that joins the two packages' peers.
    let reach = fabric_analysis::bfs_reachable(&graph, n0);
    assert!(reach.is_reachable(p0_pcie));
    for unreachable in [p0_peer, p1_pcie, p1_peer, n1, u0, u1] {
        assert!(!reach.is_reachable(unreachable), "{unreachable}");
    }
    let interconnect = fabric_analysis::bfs_reachable(&graph, p0_peer);
    assert!(interconnect.is_reachable(p1_peer));
    assert!(!interconnect.is_reachable(p0_pcie));
    assert!(!interconnect.is_reachable(p1_pcie));
    // Beside the network component there is one component per NIC (its terminal, its trace and
    // the package's terminal) and one for the interconnect (the two peers and the trace between).
    let components = fabric_analysis::StaticComponentIndex::build(&graph).unwrap();
    assert_eq!(components.component_count(), 4);
}

/// A trace is a part that forwards: a path enters one end and leaves the other. A path across a
/// board runs from a chip through the trace to another chip (the board tests above), and cutting
/// the trace's net, a vertex of the graph, separates the two ends.
#[test]
fn cutting_a_forwarding_net_separates_what_is_behind_it() {
    let design = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2;
    chip c1(.p(w1));
    chip c2(.p(w2));
    trace l(.a(w1), .b(w2));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#;
    let model = compile(
        vec![
            container("fx.rack.v1", "rack"),
            container("fx.board.v1", "board"),
            part("fx.chip.v1", "memory_chip", &[("p", &["e"])]),
            trace("fx.trace.v1", "e"),
        ],
        design,
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let (_dir, graph) = graph_of(&model.fabric);
    let (c1, c2) = (
        graph.vertex_by_path("r/b/c1/p").unwrap().index(),
        graph.vertex_by_path("r/b/c2/p").unwrap().index(),
    );
    assert!(fabric_analysis::reachability::are_connected(
        &graph,
        c1,
        c2,
        &FailureSet::new()
    ));
    let hub = graph.vertex_by_path("r/b/l#net").unwrap().id();
    let failed = graph.fail_vertices([hub]);
    assert!(!fabric_analysis::reachability::are_connected(
        &graph, c1, c2, &failed
    ));
    let simulator = fabric_analysis::FailureSimulator::new(&graph).unwrap();
    let impact = simulator.analyze_failure(&failed);
    assert!(impact.causes_partition);
    assert_eq!(impact.original_components, 1);
    assert_eq!(impact.resulting_components, 2);
}

#[test]
fn the_cardinality_the_lowering_announces_is_exactly_what_it_emits() {
    let fabric = computer_to_switch();
    let (_dir, graph) = graph_of(&fabric);
    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(graph.num_vertices(), cardinality.num_vertices);
    assert_eq!(graph.num_edges(), cardinality.num_edges);
    assert_eq!(
        graph.num_vertices(),
        fabric_verify::invariants::expected_graph_vertex_count(&fabric)
    );
    assert_eq!(
        graph.num_edges(),
        fabric_verify::invariants::expected_graph_edge_count(&fabric).unwrap()
    );
    assert!(graph
        .hierarchy_nodes()
        .unwrap()
        .any(|node| node.kind() == HierarchyKind::Other));
}

/// A board directly in a rack, with no computer, owns a trace between two parts it carries. The
/// board, both parts and the trace are nodes; the trace's terminals are the parts' terminals.
#[test]
fn a_board_directly_in_a_rack_appears_in_the_graph() {
    let design = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2;
    chip c1(.p(w1));
    chip c2(.p(w2));
    trace l(.a(w1), .b(w2));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#;
    let model = compile(
        vec![
            container("fx.rack.v1", "rack"),
            container("fx.board.v1", "board"),
            part("fx.chip.v1", "memory_chip", &[("p", &["e"])]),
            trace("fx.trace.v1", "e"),
        ],
        design,
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let (_dir, graph) = graph_of(&model.fabric);
    assert_eq!(
        kinds(&graph, "r"),
        [
            ("r", "rack"),
            ("r/b", "board"),
            ("r/b/c1", "memory_chip"),
            ("r/b/c2", "memory_chip"),
            ("r/b/l", "internal_link"),
        ]
        .map(|(path, kind)| (path.to_string(), kind.to_string()))
    );
    let trace = trace_between_paths(&graph, "r/b/c1/p", "r/b/c2/p", &FailureSet::new())
        .expect("a path across the board");
    assert_eq!(
        hop_paths(&trace),
        [
            ("r/b/c1/p", "r/b/l/a"),
            ("r/b/l/a", "r/b/l#net"),
            ("r/b/l#net", "r/b/l/b"),
            ("r/b/l/b", "r/b/c2/p"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
    );
}

/// One board in a rack carries two switches and the trace between their terminals. The trace
/// ends at the switches' ports, which are fabric ports, so a trace across the board runs from one
/// switch to the other through the board's trace.
#[test]
fn a_trace_across_a_board_joins_the_two_switches_it_carries() {
    let design = r#"
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire x, y;
    sw left(.q(x));
    sw right(.q(y));
    trace l(.a(x), .b(y));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#;
    let mut electrical_switch = switch("fx.switch.v1");
    electrical_switch["terminals"][0]["modes"] = json!(["e"]);
    electrical_switch["terminals"][0]
        .as_object_mut()
        .unwrap()
        .remove("connector");
    let model = compile(
        vec![
            container("fx.rack.v1", "rack"),
            container("fx.board.v1", "board"),
            electrical_switch,
            trace("fx.trace.v1", "e"),
        ],
        design,
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let (_dir, graph) = graph_of(&model.fabric);
    let trace = trace_between_paths(&graph, "r/b/left/q", "r/b/right/q", &FailureSet::new())
        .expect("a path across the board");
    assert_eq!(
        hop_paths(&trace),
        [
            ("r/b/left/q", "r/b/l/a"),
            ("r/b/l/a", "r/b/l#net"),
            ("r/b/l#net", "r/b/l/b"),
            ("r/b/l/b", "r/b/right/q"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
    );
}
