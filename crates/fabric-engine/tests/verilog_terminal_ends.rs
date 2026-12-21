#![cfg(feature = "verilog")]
//! RT-ARCH-799: where a cable ends and what a terminal needs.
//!
//! One construct serves every scale. A cable (a cord, a fiber) ends at a terminal of any part,
//! owned by the nearest container that carries the part, with no list of part kinds; a terminal
//! of a computer or switch is a logical port, and needs a `logical_index`, only if it carries a
//! data protocol; and a pass-through part (a coupling capacitor, a connector pair) joins the
//! traces on either side of it with electrical connectors as it does with optical ones. The
//! fixtures are illustrative parts, not vendor facts. Each test states the rule it pins.
use fabric_analysis::trace_between_paths;
use fabric_graph::{EdgeSink, FabricGraph, FailureSet, GraphBuilder, TopologyMetadata};
use serde_json::{json, Value};
use std::fs;

fn source() -> Value {
    json!({"title": "Illustrative terminal fixture", "reference": "fixture", "revision": "1"})
}

fn interface(direction: &str, terminal: &str) -> Value {
    json!({"direction": direction, "granularity": "link",
           "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
}

fn modes() -> Value {
    json!([
        {"id": "e", "protocol": "electrical"},
        {"id": "eth", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64},
         "lanes": {"literal": 1}},
        {"id": "feed", "protocol": "power", "voltage_min_mv": 207000, "voltage_max_mv": 253000},
        {"id": "usb", "protocol": "usb", "rate_bps": {"literal": 480_000_000u64}},
        {"id": "jtag", "protocol": "jtag"}
    ])
}

/// A part with the given terminals `(id, mode, direction)`, one interface per terminal.
fn part(id: &str, kind: &str, terminals: &[(&str, &str, &str)]) -> Value {
    let interfaces: serde_json::Map<String, Value> = terminals
        .iter()
        .map(|(t, _, direction)| ((*t).to_string(), interface(direction, t)))
        .collect();
    let terminals: Vec<Value> = terminals
        .iter()
        .map(|(t, mode, _)| {
            let mut terminal = json!({"id": t, "modes": [mode]});
            match *mode {
                "eth" => terminal["connector"] = json!("LcDuplex"),
                "feed" => terminal["connector"] = json!("IecC13"),
                _ => {}
            }
            terminal
        })
        .collect();
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": interfaces, "terminals": terminals, "modes": modes(), "facts": {}})
}

fn indexed(mut spec: Value, terminal: usize, index: u32) -> Value {
    spec["terminals"][terminal]["logical_index"] = json!(index);
    spec
}

fn exported(mut spec: Value, terminal: usize, instance: &[&str], interface: &str) -> Value {
    spec["terminals"][terminal]["export"] =
        json!({"instance": instance, "interface": interface, "bit": 0});
    spec
}

fn rack_units(mut spec: Value) -> Value {
    spec["facts"] = json!({"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}});
    spec
}

fn switch(id: &str, terminals: &[(&str, &str, &str)]) -> Value {
    let mut spec = rack_units(part(id, "switch", terminals));
    spec["switch_tier"] = json!("leaf");
    spec
}

fn container(id: &str, kind: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
}

fn trace(id: &str, mode: &str) -> Value {
    let mut spec = part(
        id,
        "internal_link",
        &[("a", mode, "inout"), ("b", mode, "inout")],
    );
    spec["internal_link"] = json!({"protocol": if mode == "e" { "electrical" } else { "ethernet" },
                                   "mode": mode, "topology": "point_to_point",
                                   "bidirectional": true});
    spec
}

/// A trace whose ends are soldered: no connector on either, so it makes no mating claim. The
/// helper gives an Ethernet terminal a fiber connector, which a pad of a capacitor does not mate.
fn soldered(mut spec: Value) -> Value {
    for terminal in spec["terminals"].as_array_mut().unwrap() {
        terminal.as_object_mut().unwrap().remove("connector");
    }
    spec
}

fn fiber(id: &str) -> Value {
    let mut spec = part(id, "cable", &[("a", "eth", "inout"), ("b", "eth", "inout")]);
    spec["cable"] = json!({"fiber_strands": {"literal": 2}, "medium": "fiber",
                           "positions": {"literal": 2}});
    spec["facts"] = json!({"length": {"value": {"literal": 1000}, "unit": "millimeters"}});
    spec
}

fn cord(id: &str) -> Value {
    let mut spec = part(
        id,
        "cable",
        &[("a", "feed", "inout"), ("b", "feed", "inout")],
    );
    spec["cable"] = json!({"medium": "copper", "positions": {"literal": 3}});
    spec["facts"] = json!({"length": {"value": {"literal": 2000}, "unit": "millimeters"}});
    spec
}

fn connectors() -> Value {
    json!([{"id": "IecC13", "kind": "electrical", "positions": 3},
           {"id": "Smd0402", "kind": "electrical", "positions": 2}])
}

#[derive(Debug)]
struct EndsModel {
    fabric: fabric_model::FabricDef,
}

fn compile(components: Vec<Value>, design: &str) -> anyhow::Result<EndsModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1", "connectors": connectors(),
                       "components": components});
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
    match physical::build_archive_with(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            allow_failed_conductor_checks: true,
            ..Default::default()
        },
    ) {
        Ok(_) => {
            let (_, db) = physical::open_archive(archive.path())?;
            let stored = physical::load_primary(&db)?;
            Ok(EndsModel {
                fabric: stored.fabric()?,
            })
        }
        Err(err) => {
            if let Some(failed) = err.downcast_ref::<physical::FailedChecks>() {
                if failed.violations.is_empty() {
                    if let Some(stored) = &failed.component_disclosures {
                        return Ok(EndsModel {
                            fabric: stored.fabric()?,
                        });
                    }
                }
            }
            Err(err)
        }
    }
}

/// The failed rows of the rules over the built model (`validate` reports them): power and
/// connector mating.
fn failed_rows(model: &EndsModel) -> Vec<String> {
    fabric_verify::conductor_checks::conductor_checks(&model.fabric)
        .into_iter()
        .filter(|row| !row.passed)
        .map(|row| format!("{}: {}", row.check_name(), row.message))
        .collect()
}

fn accepted(components: Vec<Value>, design: &str) -> EndsModel {
    let model = compile(components, design).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(failed_rows(&model).is_empty(), "{:?}", failed_rows(&model));
    model
}

/// What a design is refused with: a lowering error, or the failed rows of a rule over the model.
fn rejected(components: Vec<Value>, design: &str) -> String {
    match compile(components, design) {
        Ok(model) => {
            let failed = failed_rows(&model);
            assert!(!failed.is_empty(), "the design must be rejected");
            failed.join("; ")
        }
        Err(error) => format!("{error:#}"),
    }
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

fn hops(graph: &FabricGraph, from: &str, to: &str) -> Vec<(String, String)> {
    let trace = trace_between_paths(graph, from, to, &FailureSet::new())
        .unwrap_or_else(|error| panic!("no path {from} to {to}: {error:?}"));
    trace
        .segments
        .iter()
        .map(|s| (s.from.path.clone(), s.to.path.clone()))
        .collect()
}

fn fabric_terminals(model: &EndsModel, owner: &str) -> Vec<(String, String)> {
    let view = model.fabric.internal_topology.as_ref().expect("topology");
    view.instances
        .iter()
        .filter(|instance| instance.owner_path == owner)
        .flat_map(|instance| &instance.fabric_terminals)
        .map(|end| (end.component.clone(), end.port.clone().unwrap()))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// A terminal of a computer or switch is a logical port only if it carries a data protocol.
// ---------------------------------------------------------------------------------------------

const SWITCH_WITH_UTILITIES: &str = r#"
(* blackbox, rt_spec = "fx.switch.v1" *)
module sw(inout wire t0, input wire ac, inout wire usb, inout wire dbg); endmodule
module design;
    sw s();
endmodule
"#;

fn utility_switch(index_power: bool) -> Value {
    let spec = switch(
        "fx.switch.v1",
        &[
            ("t0", "eth", "inout"),
            ("ac", "feed", "input"),
            ("usb", "usb", "inout"),
            ("dbg", "jtag", "inout"),
        ],
    );
    let mut spec = indexed(spec, 0, 0);
    // Nothing is plugged into the utility terminals in these designs.
    for interface in ["t0", "ac", "usb", "dbg"] {
        spec["interfaces"][interface]["required"] = json!(false);
    }
    if index_power {
        indexed(spec, 1, 1)
    } else {
        spec
    }
}

/// Accept: a power inlet, a USB port and a debug port need no index. Only the data terminal is
/// a logical port, so only it is counted, bound and given a vertex as the switch's port.
#[test]
fn power_usb_and_debug_terminals_of_a_device_need_no_logical_index() {
    let model = accepted(vec![utility_switch(false)], SWITCH_WITH_UTILITIES);
    let ports: Vec<_> = model.fabric.switches[0]
        .ports
        .iter()
        .map(|p| p.path.as_str())
        .collect();
    assert_eq!(ports, ["s/t0"]);
    assert_eq!(model.fabric.switches[0].num_ports, 1);
}

/// Unchanged: a terminal that does declare an index is a port whatever it carries, so a design
/// that indexed its power inlets keeps them as ports.
#[test]
fn a_power_terminal_with_an_index_is_still_a_port() {
    let model = accepted(vec![utility_switch(true)], SWITCH_WITH_UTILITIES);
    let ports: Vec<_> = model.fabric.switches[0]
        .ports
        .iter()
        .map(|p| p.path.as_str())
        .collect();
    assert_eq!(ports, ["s/t0", "s/ac"]);
}

/// Reject: a data terminal that forgets its index is still an error, naming the terminal.
#[test]
fn a_data_terminal_without_a_logical_index_is_still_rejected() {
    let mut spec = switch(
        "fx.switch.v1",
        &[
            ("t0", "eth", "inout"),
            ("ac", "feed", "input"),
            ("usb", "usb", "inout"),
            ("dbg", "jtag", "inout"),
        ],
    );
    for interface in ["t0", "ac", "usb", "dbg"] {
        spec["interfaces"][interface]["required"] = json!(false);
    }
    let error = rejected(vec![spec], SWITCH_WITH_UTILITIES);
    assert!(error.contains("missing logical index for s/t0"), "{error}");
}

// ---------------------------------------------------------------------------------------------
// A cable ends at a terminal of any part.
// ---------------------------------------------------------------------------------------------

const SWITCH_TO_STORAGE: &str = r#"
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.store.v1" *) module store(inout wire q); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
module design;
    wire x, y;
    sw s(.q(x));
    store d(.q(y));
    fiber cable(.a(x), .b(y));
endmodule
"#;

fn switch_to_storage_specs() -> Vec<Value> {
    vec![
        indexed(switch("fx.switch.v1", &[("q", "eth", "inout")]), 0, 0),
        part("fx.store.v1", "storage_device", &[("q", "eth", "inout")]),
        fiber("fx.fiber.v1"),
    ]
}

/// Accept: a cable ends at a storage device, a part that is neither a computer, a switch nor a
/// panel. The device owns its own end, the graph has a terminal vertex for it, and `trace`
/// crosses the cable to it. (This was the pin "a cable cannot end at a storage device terminal".)
#[test]
fn a_cable_ends_at_a_terminal_of_a_part_that_is_not_a_device() {
    let model = accepted(switch_to_storage_specs(), SWITCH_TO_STORAGE);
    assert_eq!(
        fabric_terminals(&model, "d"),
        [(".".to_string(), "q".to_string())]
    );
    let connection = &model.fabric.connections[0];
    let mut ends = [connection.src_path.as_str(), connection.dst_path.as_str()];
    ends.sort();
    assert_eq!(ends, ["d/q", "s/q"]);
    let (_dir, graph) = graph_of(&model.fabric);
    assert!(graph.vertices().any(|v| v.path() == "d/q"));
    let segments = hops(&graph, "s/q", "d/q");
    assert_eq!(segments.len(), 1, "{segments:?}");
}

const CORD_BETWEEN_CONTAINERS: &str = r#"
(* blackbox, rt_spec = "fx.ups.v1" *) module ups(output wire out); endmodule
(* blackbox, rt_spec = "fx.pdu.v1" *) module pdu(input wire feed); endmodule
(* blackbox, rt_spec = "fx.cord.v1" *) module cord(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *)
module rack(input wire ac);
    pdu p(.feed(ac));
endmodule
(* rt_spec = "fx.site.v1" *)
module site;
    wire w1, w2;
    ups u(.out(w1));
    rack r(.ac(w2));
    cord c(.a(w1), .b(w2));
endmodule
module design;
    site s();
endmodule
"#;

fn cord_between_containers(pdu_range: (u64, u64)) -> Vec<Value> {
    let mut pdu = part("fx.pdu.v1", "component", &[("feed", "feed", "input")]);
    pdu["modes"][2]["voltage_min_mv"] = json!(pdu_range.0);
    pdu["modes"][2]["voltage_max_mv"] = json!(pdu_range.1);
    // A rack declares no terminals: the cord reaches the PDU through the rack's transparent port.
    let rack = container("fx.rack.v1", "rack");
    vec![
        container("fx.site.v1", "datacenter"),
        part("fx.ups.v1", "component", &[("out", "feed", "output")]),
        pdu,
        rack,
        cord("fx.cord.v1"),
    ]
}

/// Accept: a cord ends on a UPS in the site and on a PDU in a rack. Each end is owned by the
/// nearest container that carries its part (the site, the rack), neither part is a computer,
/// a switch or a panel, and the rack's exported terminal is the PDU's own. The graph has one
/// terminal vertex per end, owned by the part's node, and `trace` crosses the cord.
#[test]
fn a_cord_ends_on_parts_owned_by_different_containers() {
    let model = accepted(
        cord_between_containers((207000, 253000)),
        CORD_BETWEEN_CONTAINERS,
    );
    assert_eq!(
        fabric_terminals(&model, "s"),
        [("u".to_string(), "out".to_string())]
    );
    assert_eq!(
        fabric_terminals(&model, "s/r"),
        [("p".to_string(), "feed".to_string())]
    );
    let (_dir, graph) = graph_of(&model.fabric);
    for path in ["s/u/out", "s/r/p/feed"] {
        assert!(graph.vertices().any(|v| v.path() == path), "{path}");
    }
    let nodes: Vec<_> = graph
        .hierarchy_nodes()
        .unwrap()
        .filter(|node| ["s/u", "s/r/p"].contains(&node.label()))
        .map(|node| (node.label().to_string(), node.kind_name().to_string()))
        .collect();
    let mut nodes = nodes;
    nodes.sort();
    assert_eq!(
        nodes,
        [("s/r/p", "component"), ("s/u", "component")].map(|(a, b)| (a.into(), b.into()))
    );
    assert_eq!(
        hops(&graph, "s/u/out", "s/r/p/feed"),
        [("s/u/out".to_string(), "s/r/p/feed".to_string())]
    );
}

/// Reject: the checks of a cable apply at a generalized end as at a device port. A UPS that can
/// deliver more than the PDU accepts is refused, naming both terminals.
#[test]
fn a_cord_to_a_part_that_is_no_device_is_still_checked_for_voltage() {
    let error = rejected(
        cord_between_containers((220000, 240000)),
        CORD_BETWEEN_CONTAINERS,
    );
    assert!(
        error.contains("s/u/out") && error.contains("s/r/p/feed") && error.contains("delivers"),
        "{error}"
    );
}

const CORD_TO_COMPUTER: &str = r#"
(* blackbox, rt_spec = "fx.ups.v1" *) module ups(output wire out); endmodule
(* blackbox, rt_spec = "fx.psu.v1" *) module psu(input wire ac); endmodule
(* blackbox, rt_spec = "fx.cord.v1" *) module cord(inout wire a, b); endmodule
(* rt_spec = "fx.node.v1" *)
module node(input wire ac);
    psu p(.ac(ac));
endmodule
(* rt_spec = "fx.site.v1" *)
module site;
    wire w1, w2;
    ups u(.out(w1));
    node n(.ac(w2));
    cord c(.a(w1), .b(w2));
endmodule
module design;
    site s();
endmodule
"#;

fn cord_to_computer() -> Vec<Value> {
    let node = rack_units(exported(
        part("fx.node.v1", "computer", &[("ac", "feed", "input")]),
        0,
        &["p"],
        "ac",
    ));
    vec![
        container("fx.site.v1", "datacenter"),
        part("fx.ups.v1", "component", &[("out", "feed", "output")]),
        node,
        part("fx.psu.v1", "component", &[("ac", "feed", "input")]),
        cord("fx.cord.v1"),
    ]
}

/// Accept: a cord ends on a computer's inlet, which carries power only and so is no logical
/// port. The end is the computer's terminal (the face it exports from its PSU), listed in the
/// topology of the site that carries the computer; the PSU's inlet is bound to it, so the PSU
/// and the computer's inlet are one vertex; the computer still has no NIC.
#[test]
fn a_cord_ends_on_a_device_terminal_that_nothing_enumerates() {
    let model = accepted(cord_to_computer(), CORD_TO_COMPUTER);
    assert!(model.fabric.computes[0].ports.is_empty());
    assert_eq!(model.fabric.computes[0].num_nics, 0);
    assert_eq!(
        fabric_terminals(&model, "s"),
        [
            ("n".to_string(), "ac".to_string()),
            ("u".to_string(), "out".to_string())
        ]
    );
    let view = model.fabric.internal_topology.as_ref().unwrap();
    let node = view
        .instances
        .iter()
        .find(|instance| instance.owner_path == "s/n")
        .expect("the computer's own topology");
    assert_eq!(
        node.bindings
            .iter()
            .map(|b| (b.endpoint.component.as_str(), b.fabric_port_path.as_str()))
            .collect::<Vec<_>>(),
        [("p", "s/n/ac")]
    );
    let (_dir, graph) = graph_of(&model.fabric);
    assert_eq!(
        hops(&graph, "s/u/out", "s/n/ac"),
        [("s/u/out".to_string(), "s/n/ac".to_string())]
    );
}

// ---------------------------------------------------------------------------------------------
// A pass-through part joins what is linked to either side of it, with electrical connectors.
// ---------------------------------------------------------------------------------------------

const TRACES_THROUGH_A_CAP: &str = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.cap.v1" *) module cap(inout wire f0, b0); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2, w3, w4;
    chip c1(.p(w1));
    trace t1(.a(w1), .b(w2));
    cap cp(.f0(w2), .b0(w3));
    trace t2(.a(w3), .b(w4));
    chip c2(.p(w4));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#;

/// A coupling capacitor: a panel with one electrical connector pair and straight-through wiring.
fn cap(front_mode: &str, back_mode: &str) -> Value {
    let mut spec = part(
        "fx.cap.v1",
        "panel",
        &[("f0", front_mode, "inout"), ("b0", back_mode, "inout")],
    );
    for terminal in spec["terminals"].as_array_mut().unwrap() {
        terminal["connector"] = json!("Smd0402");
    }
    spec["panel"] = json!({"front": ["f0"], "back": ["b0"], "wiring": "straight_through",
                           "strand_continuity": "identity"});
    spec
}

fn traces_through_a_cap() -> Vec<Value> {
    vec![
        container("fx.rack.v1", "rack"),
        container("fx.board.v1", "board"),
        part("fx.chip.v1", "memory_chip", &[("p", "e", "inout")]),
        trace("fx.trace.v1", "e"),
        cap("e", "e"),
    ]
}

/// Accept: two traces meet at a capacitor with electrical connectors, on a board in a rack. The
/// capacitor joins the owner's topology as a part with terminals and wires its front to its
/// back as a package wires a ball to a pad, so a path from one chip to the other crosses it.
/// The capacitor is also the rack's panel inventory, with the electrical connector it declares.
#[test]
fn a_pass_through_part_joins_the_traces_on_either_side_with_electrical_connectors() {
    let model = accepted(traces_through_a_cap(), TRACES_THROUGH_A_CAP);
    assert_eq!(model.fabric.panels.len(), 1);
    assert_eq!(model.fabric.panels[0].connector_type, "Smd0402");
    let (_dir, graph) = graph_of(&model.fabric);
    let path = hops(&graph, "r/b/c1/p", "r/b/c2/p");
    let wire = path
        .iter()
        .position(|(a, b)| a == "r/b/cp/f0" && b == "r/b/cp/b0")
        .unwrap_or_else(|| panic!("the path does not cross the capacitor: {path:?}"));
    assert_eq!(path[wire - 1].0, "r/b/t1/b");
    assert_eq!(path[wire + 1].1, "r/b/t2/a");
}

const MIXED_PROTOCOL_CAP: &str = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.chip2.v1" *) module chip2(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.trace2.v1" *) module trace2(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.cap.v1" *) module cap(inout wire f0, b0); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2, w3, w4;
    chip c1(.p(w1));
    trace t1(.a(w1), .b(w2));
    cap cp(.f0(w2), .b0(w3));
    trace2 t2(.a(w3), .b(w4));
    chip2 c2(.p(w4));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#;

/// Reject: a pass-through part carries one protocol from its front to its back; one that turns
/// an electrical conductor into an Ethernet one is no wire, and the error names both terminals.
#[test]
fn a_pass_through_part_must_carry_one_protocol_from_front_to_back() {
    let error = rejected(
        vec![
            container("fx.rack.v1", "rack"),
            container("fx.board.v1", "board"),
            part("fx.chip.v1", "memory_chip", &[("p", "e", "inout")]),
            part("fx.chip2.v1", "memory_chip", &[("p", "eth", "inout")]),
            trace("fx.trace.v1", "e"),
            soldered(trace("fx.trace2.v1", "eth")),
            cap("e", "eth"),
        ],
        MIXED_PROTOCOL_CAP,
    );
    assert!(
        error.contains("must carry one protocol") && error.contains("f0") && error.contains("b0"),
        "{error}"
    );
}

const CAP_IN_A_COMPUTER: &str = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.cap.v1" *) module cap(inout wire f0, b0); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2, w3, w4;
    chip c1(.p(w1));
    trace t1(.a(w1), .b(w2));
    cap cp(.f0(w2), .b0(w3));
    trace t2(.a(w3), .b(w4));
    chip c2(.p(w4));
endmodule
(* rt_spec = "fx.host.v1" *)
module host;
    board b();
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    host h();
endmodule
module design;
    rack r();
endmodule
"#;

/// Accept: the same capacitor on a board inside a computer is a part of that computer. It is
/// not rack inventory (it has no rack unit and nothing to patch), so the model has no panel
/// for it, and a path along the traces still crosses it.
#[test]
fn a_pass_through_part_inside_a_computer_is_not_rack_inventory() {
    let mut specs = traces_through_a_cap();
    specs.push(container("fx.host.v1", "computer"));
    let model = accepted(specs, CAP_IN_A_COMPUTER);
    assert!(model.fabric.panels.is_empty());
    let (_dir, graph) = graph_of(&model.fabric);
    let path = hops(&graph, "r/h/b/c1/p", "r/h/b/c2/p");
    assert!(
        path.iter()
            .any(|(a, b)| a == "r/h/b/cp/f0" && b == "r/h/b/cp/b0"),
        "{path:?}"
    );
}

const UNCORDED_COMPUTER: &str = r#"
(* blackbox, rt_spec = "fx.psu.v1" *) module psu(input wire ac); endmodule
(* rt_spec = "fx.node.v1" *)
module node(input wire ac);
    psu p(.ac(ac));
endmodule
module design;
    wire w;
    node n(.ac(w));
endmodule
"#;

/// Accept: a computer's inlet that no cord is plugged into is not a vertex of the graph and its
/// PSU's terminal is not bound to anything. Only an end of a cable is listed and bound.
#[test]
fn a_device_terminal_no_cable_ends_on_is_neither_listed_nor_bound() {
    let mut node = rack_units(exported(
        part("fx.node.v1", "computer", &[("ac", "feed", "input")]),
        0,
        &["p"],
        "ac",
    ));
    node["interfaces"]["ac"]["required"] = json!(false);
    let mut psu = part("fx.psu.v1", "component", &[("ac", "feed", "input")]);
    psu["interfaces"]["ac"]["required"] = json!(false);
    let model = accepted(vec![node, psu], UNCORDED_COMPUTER);
    let view = model.fabric.internal_topology.as_ref().unwrap();
    assert!(view
        .instances
        .iter()
        .all(|i| i.fabric_terminals.is_empty() && i.bindings.is_empty()));
    let (_dir, graph) = graph_of(&model.fabric);
    assert!(!graph.vertices().any(|v| v.path() == "n/ac"));
}

// ---------------------------------------------------------------------------------------------
// The materialized view serves a cable that ends on a terminal as it serves any other cable
// (RT-ARCH-803).
// ---------------------------------------------------------------------------------------------

/// The oracle for where a part is: the rack that carries it (the part itself when it is a rack),
/// else the part. It walks the explicit parent rows of the design, with no function of the
/// product.
fn walked_locale(fabric: &fabric_model::FabricDef, owner: &str) -> String {
    use fabric_model::schema::NodeKind;
    let row = |path: &str| fabric.graph_hierarchy.iter().find(|row| row.path == path);
    let mut at = Some(owner.to_string());
    while let Some(path) = at {
        let Some(row) = row(&path) else { break };
        if row.kind == NodeKind::Rack {
            return path;
        }
        at = row.parent_path.clone();
    }
    owner.to_string()
}

/// The owner of a terminal as the design states it: the part's own hierarchy node when the
/// instance's topology lists it as a component the owner carries, else the instance owner.
fn walked_terminal_owner(fabric: &fabric_model::FabricDef, path: &str) -> String {
    let view = fabric.internal_topology.as_ref().unwrap();
    for instance in &view.instances {
        for end in &instance.fabric_terminals {
            if instance.fabric_terminal_path(end).as_deref() == Some(path) {
                let part = format!("{}/{}", instance.owner_path, end.component);
                let is_node = fabric.graph_hierarchy.iter().any(|row| row.path == part);
                return if is_node {
                    part
                } else {
                    instance.owner_path.clone()
                };
            }
        }
    }
    panic!("{path} is no fabric terminal");
}

/// Materialize without authored cable identities, so every cable gets its generated one, and
/// return the view with the cables' end paths `(id, a, b)`.
fn materialized_without_authored_ids(
    model: &EndsModel,
) -> (
    fabric_model::FabricDef,
    fabric_model::materialized::MaterializedView,
    Vec<(String, String, String)>,
) {
    let mut fabric = model.fabric.clone();
    for connector in &mut fabric.connectors {
        connector.authored_cable_id = None;
    }
    // Source origins name cables by their authored identity.
    fabric.source_origins = None;
    let view = fabric_engine::materialization::materialize(
        &fabric,
        fabric_model::MaterializeDefaults::default(),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let bind = |id: &fabric_model::connector_id::ConnectorId| {
        view.connectors
            .iter()
            .find(|c| &c.id == id)
            .and_then(|c| c.bind_port.clone())
            .expect("a bound connector")
    };
    let ends = view
        .cables
        .iter()
        .map(|c| (c.id.clone(), bind(&c.connector_a), bind(&c.connector_b)))
        .collect();
    (fabric, view, ends)
}

/// A cord from a UPS to a PDU in a rack: both ends are terminals of parts that are no device.
/// The view is built, each cable is named `{kind}.{locale}.{seq}` with the locale of each end
/// found by the rule (the rack above the end's owner, else the owner), and the independent
/// trust re-derivation agrees with the materializer.
#[test]
fn the_materialized_view_names_a_cord_between_terminals_and_the_trust_rederivation_agrees() {
    let model = accepted(
        cord_between_containers((207000, 253000)),
        CORD_BETWEEN_CONTAINERS,
    );
    let (fabric, view, ends) = materialized_without_authored_ids(&model);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let (id, a, b) = &ends[0];
    let mut locales =
        [a, b].map(|path| walked_locale(&fabric, &walked_terminal_owner(&fabric, path)));
    locales.sort();
    // The PDU is carried by the rack `s/r`; the UPS by the site `s`, which no rack carries.
    assert_eq!(locales, ["s", "s/r"]);
    assert_eq!(id, &format!("direct.{}__{}.0000", locales[0], locales[1]));
    let unmet = fabric_trust::validate_materialized(&fabric, &view);
    assert!(unmet.is_empty(), "{unmet:?}");
}

/// A cord to a computer's power inlet is named and located as a cable between two device ports:
/// the inlet is the computer's, so it is where the computer's own ports are.
#[test]
fn a_cord_to_a_computers_inlet_is_where_the_computer_is() {
    let model = accepted(cord_to_computer(), CORD_TO_COMPUTER);
    let (fabric, view, ends) = materialized_without_authored_ids(&model);
    assert_eq!(ends.len(), 1, "{ends:?}");
    let (id, a, b) = &ends[0];
    let mut locales =
        [a, b].map(|path| walked_locale(&fabric, &walked_terminal_owner(&fabric, path)));
    locales.sort();
    assert_eq!(id, &format!("direct.{}__{}.0000", locales[0], locales[1]));
    assert!(id.starts_with("direct.") && id.contains("s/n"), "{id}");
    let unmet = fabric_trust::validate_materialized(&fabric, &view);
    assert!(unmet.is_empty(), "{unmet:?}");
}
