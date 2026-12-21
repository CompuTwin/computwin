#![cfg(feature = "verilog")]
//! RT-ARCH-799 and RT-ARCH-802: a part that says it forwards joins its terminals.
//!
//! A path passes through a part only if the part forwards, and the graph joins terminals one way:
//! the part owns a hub and each terminal has an `InternalForwarding` edge to it. The existing
//! specification field `forwarding: all_ports` says it for any part that can own the hub (a
//! connector cage, a PCIe switch, a bridge chip), not only for an NVLink chip. A part that does
//! not say it does not forward. The fixtures are illustrative parts, not vendor facts.
use fabric_analysis::trace_between_paths;
use fabric_graph::{EdgeSink, FabricGraph, FailureSet, GraphBuilder, TopologyMetadata};
use serde_json::{json, Value};
use std::fs;

fn source() -> Value {
    json!({"title": "Illustrative forwarding fixture", "reference": "fixture", "revision": "1"})
}

fn terminal_interface(terminal: &str) -> Value {
    json!({"direction": "inout", "granularity": "link",
           "binding": {"kind": "fixed", "terminals": [terminal]}, "required": false})
}

fn part(id: &str, kind: &str, terminals: &[&str]) -> Value {
    let interfaces: serde_json::Map<String, Value> = terminals
        .iter()
        .map(|t| ((*t).to_string(), terminal_interface(t)))
        .collect();
    let terminals: Vec<Value> = terminals
        .iter()
        .map(|t| json!({"id": t, "modes": ["pcie"], "connector": "Smd0402"}))
        .collect();
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": interfaces, "terminals": terminals,
           "modes": [{"id": "pcie", "protocol": "pcie"}], "facts": {}})
}

fn forwarding(mut spec: Value) -> Value {
    spec["forwarding"] = json!("all_ports");
    spec
}

fn cable(id: &str) -> Value {
    let mut spec = part(id, "cable", &["a", "b"]);
    spec["interfaces"]["a"]["required"] = json!(true);
    spec["interfaces"]["b"]["required"] = json!(true);
    spec["cable"] = json!({"medium": "copper", "positions": {"literal": 2}});
    spec["facts"] = json!({"length": {"value": {"literal": 300}, "unit": "millimeters"}});
    spec
}

const DESIGN: &str = r#"
(* blackbox, rt_spec = "fx.end.v1" *) module endpoint(inout wire t); endmodule
(* blackbox, rt_spec = "fx.hub.v1" *) module hub(inout wire p0, p1); endmodule
(* blackbox, rt_spec = "fx.link.v1" *) module link(inout wire a, b); endmodule
module design;
    wire ta, tb, h0, h1;
    endpoint a(.t(ta)); endpoint b(.t(tb));
    hub h(.p0(h0), .p1(h1));
    link la(.a(ta), .b(h0));
    link lb(.a(tb), .b(h1));
endmodule
"#;

fn constraints() -> &'static str {
    "create_network_domain pair\n\
     set_property RT_REACHABILITY_TERMINALS [concat [get_pins {a/t}] [get_pins {b/t}]] \
     [get_domains pair]\n"
}

#[derive(Debug)]
struct ForwardingModel {
    fabric: fabric_model::FabricDef,
}

fn compile(hub: Value, constraints: &str) -> anyhow::Result<ForwardingModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1",
        "connectors": [{"id": "Smd0402", "kind": "electrical", "positions": 2}],
        "components": [part("fx.end.v1", "component", &["t"]), hub, cable("fx.link.v1")]});
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), DESIGN).unwrap();
    fs::write(dir.path().join("constraints.tcl"), constraints).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": ["constraints.tcl"],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    let archive = tempfile::tempdir()?;
    physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(ForwardingModel {
        fabric: stored.fabric()?,
    })
}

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

/// Accept: a part that says it forwards passes a path from one end to the other, whatever its
/// kind: a connector cage, a PCIe switch, and a plain `component` that shares its kind with the
/// two parts at the ends that do not forward. The graph gets one hub for it, and `trace` goes
/// through the hub by forwarding edges.
#[test]
fn a_part_that_says_it_forwards_passes_a_path() {
    for kind in ["connector_cage", "pcie_switch", "component"] {
        let compiled = compile(
            forwarding(part("fx.hub.v1", kind, &["p0", "p1"])),
            constraints(),
        )
        .unwrap_or_else(|error| panic!("{kind}: {error:#}"));
        let (_dir, graph) = graph_of(&compiled.fabric);
        let hubs: Vec<_> = graph
            .vertices()
            .filter(|v| v.kind_flags().forwarding_hub)
            .map(|v| v.path().to_string())
            .collect();
        // The part's hub is the only one in the design.
        assert_eq!(hubs, ["h#net"], "{kind}: {hubs:?}");
        let trace = trace_between_paths(&graph, "a/t", "b/t", &FailureSet::new())
            .unwrap_or_else(|error| panic!("{kind}: {error:?}"));
        let path: Vec<String> = trace
            .segments
            .iter()
            .flat_map(|s| [s.from.path.clone(), s.to.path.clone()])
            .collect();
        assert!(path.iter().any(|p| p == "h#net"), "{kind}: {path:?}");
    }
}

/// Reject: the same part without the field does not forward, so the members of the domain are
/// not connected and the design is refused with the hop obligation. The part is not special: a
/// path crosses it only because its specification says so.
#[test]
fn a_part_that_does_not_say_it_forwards_does_not_pass_a_path() {
    let error = compile(
        part("fx.hub.v1", "connector_cage", &["p0", "p1"]),
        constraints(),
    )
    .err()
    .map(|error| format!("{error:#}"))
    .expect("the design must be rejected");
    assert!(
        error.contains("hop domain domain:pair") && error.contains("are unreachable"),
        "{error}"
    );
}

/// The field is for the parts that can own a hub: a computer is an endpoint for signals and is
/// refused, naming the rule.
#[test]
fn a_computer_cannot_say_it_forwards() {
    let error = compile(
        forwarding(part("fx.hub.v1", "computer", &["p0", "p1"])),
        constraints(),
    )
    .err()
    .map(|error| format!("{error:#}"))
    .expect("the design must be rejected");
    assert!(error.contains("forwarding requires terminals"), "{error}");
}
