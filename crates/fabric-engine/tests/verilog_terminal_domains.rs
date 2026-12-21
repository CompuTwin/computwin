#![cfg(feature = "verilog")]
//! RT-ARCH-799: a reachability domain is a set of terminals.
//!
//! A domain accepts the terminals of any part with any protocol, not only computer NIC ports.
//! The same checks run over it as over a NIC domain: the exact hop obligation (reachability and
//! the bound), disjoint membership, and the rule that every NIC is in a domain. That last rule
//! is about its subject, a logical (indexed) network port; a terminal with no index is in a
//! domain only if the design says so. The fixtures are illustrative parts, not vendor facts.
use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use serde_json::{json, Value};
use std::fs;

fn source() -> Value {
    json!({"title": "Illustrative domain fixture", "reference": "fixture", "revision": "1"})
}

/// A part with one terminal `t` of the given mode and kind, optionally a logical port.
fn part(id: &str, kind: &str, mode: &str, index: Option<u32>) -> Value {
    let mut terminal = json!({"id": "t", "modes": [mode]});
    match mode {
        "eth" => terminal["connector"] = json!("LcDuplex"),
        _ => terminal["connector"] = json!("Smd0402"),
    }
    if let Some(index) = index {
        terminal["logical_index"] = json!(index);
    }
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": {"t": {"direction": "inout", "granularity": "link",
               "binding": {"kind": "fixed", "terminals": ["t"]}, "required": false}},
           "terminals": [terminal],
           "modes": [
               {"id": "eth", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64},
                "lanes": {"literal": 1}},
               {"id": "jtag", "protocol": "jtag"}
           ],
           "facts": {}})
}

fn cable(id: &str, mode: &str) -> Value {
    let (connector, medium) = if mode == "eth" {
        ("LcDuplex", "fiber")
    } else {
        ("Smd0402", "copper")
    };
    let mut spec = part(id, "cable", mode, None);
    spec["interfaces"] = json!({
        "a": {"direction": "inout", "granularity": "link",
              "binding": {"kind": "fixed", "terminals": ["a"]}, "required": true},
        "b": {"direction": "inout", "granularity": "link",
              "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true}});
    spec["terminals"] = json!([
        {"id": "a", "modes": [mode], "connector": connector},
        {"id": "b", "modes": [mode], "connector": connector}]);
    spec["cable"] = if mode == "eth" {
        json!({"fiber_strands": {"literal": 2}, "medium": medium,
               "positions": {"literal": 2}})
    } else {
        json!({"medium": medium, "positions": {"literal": 2}})
    };
    spec["facts"] = json!({"length": {"value": {"literal": 1000}, "unit": "millimeters"}});
    spec
}

/// A two-port leaf switch, so that two hosts can share it.
fn switch(id: &str) -> Value {
    let mut spec = part(id, "switch", "eth", Some(0));
    spec["interfaces"]["t"]["binding"]["terminals"] = json!(["t0", "t1"]);
    spec["terminals"] = json!([
        {"id": "t0", "modes": ["eth"], "logical_index": 0, "connector": "LcDuplex"},
        {"id": "t1", "modes": ["eth"], "logical_index": 1, "connector": "LcDuplex"}]);
    spec["switch_tier"] = json!("leaf");
    spec["facts"] = json!({"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}});
    spec
}

#[derive(Debug)]
struct DomainModel {
    archive: Option<tempfile::TempDir>,
    fabric: fabric_model::FabricDef,
}

fn compile(components: Vec<Value>, design: &str, constraints: &str) -> anyhow::Result<DomainModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1",
        "connectors": [{"id": "Smd0402", "kind": "electrical", "positions": 2}],
        "components": components});
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), design).unwrap();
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
    match physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    ) {
        Ok(_) => {
            let (_, db) = physical::open_archive(archive.path())?;
            let stored = physical::load_primary(&db)?;
            Ok(DomainModel {
                archive: Some(archive),
                fabric: stored.fabric()?,
            })
        }
        Err(err) => {
            if let Some(failed) = err.downcast_ref::<physical::FailedChecks>() {
                let only_reach = failed.violations.is_empty()
                    && failed
                        .checks
                        .report
                        .checks()
                        .iter()
                        .filter(|r| {
                            !r.passed && r.severity == fabric_validate::CheckSeverity::Error
                        })
                        .all(|r| {
                            matches!(
                                r.check_name(),
                                "graph.full_mesh_reachability"
                                    | "graph.fabric_only_reachability"
                                    | "graph.no_partitions"
                            )
                        });
                if only_reach {
                    if let Some(stored) = &failed.component_disclosures {
                        return Ok(DomainModel {
                            archive: None,
                            fabric: stored.fabric()?,
                        });
                    }
                }
            }
            Err(err)
        }
    }
}

fn accepted(components: Vec<Value>, design: &str, constraints: &str) -> DomainModel {
    compile(components, design, constraints).unwrap_or_else(|error| panic!("{error:#}"))
}

fn rejected(components: Vec<Value>, design: &str, constraints: &str) -> String {
    match compile(components, design, constraints) {
        Ok(_) => panic!("the design must be rejected"),
        Err(error) => format!("{error:#}"),
    }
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

/// A jtag part `fx.dev.v1` ("a", "b", "c", ...) cabled in pairs by `fx.link.v1`.
fn debug_specs() -> Vec<Value> {
    vec![
        part("fx.dev.v1", "component", "jtag", None),
        cable("fx.link.v1", "jtag"),
    ]
}

const DEBUG_DEVICES: &str = r#"
(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire t); endmodule
(* blackbox, rt_spec = "fx.link.v1" *) module link(inout wire a, b); endmodule
module design;
    wire ta, tb, tc, td, te;
    dev a(.t(ta)); dev b(.t(tb)); dev c(.t(tc)); dev d(.t(td)); dev e(.t(te));
    link ab(.a(ta), .b(tb));
    link cd(.a(tc), .b(td));
endmodule
"#;

fn domain(name: &str, pins: &[&str]) -> String {
    let pins: Vec<String> = pins.iter().map(|p| format!("[get_pins {{{p}}}]")).collect();
    format!(
        "create_network_domain {name}\n\
         set_property RT_REACHABILITY_TERMINALS [concat {}] [get_domains {name}]\n",
        pins.join(" ")
    )
}

/// The domain error with names and paths replaced, so two scales compare as templates.
fn template(error: &str) -> String {
    let line = error
        .lines()
        .find(|line| line.contains("hop domain"))
        .unwrap_or_else(|| panic!("no hop domain failure in {error}"));
    let line = &line[line.find("hop domain").unwrap()..];
    line.split_whitespace()
        .map(|word| {
            if word.starts_with("domain:") {
                "<domain>"
            } else if word.contains('/') || word.len() == 1 {
                "<terminal>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Accept: a domain of terminals that are no NIC (two debug terminals of parts, no logical
/// index). The persisted model carries the members, the graph gives them the endpoint kind, and
/// a debug terminal outside every domain stays an ordinary terminal vertex.
#[test]
fn a_domain_of_non_nic_terminals_is_admitted_persisted_and_made_endpoints() {
    let compiled = accepted(
        debug_specs(),
        DEBUG_DEVICES,
        &domain("rec", &["a/t", "b/t"]),
    );
    assert_eq!(
        compiled.fabric.required_reachability_domains["domain:rec"],
        ["a/t", "b/t"]
    );
    assert!(compiled.fabric.computes.is_empty());
    if let Some(archive) = &compiled.archive {
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let restored = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        assert_eq!(
            restored.required_reachability_domains,
            compiled.fabric.required_reachability_domains
        );
    }

    let (_dir, graph) = graph_of(&compiled.fabric);
    let kind = |path: &str| {
        let vertex = graph
            .vertex_by_path(path)
            .unwrap_or_else(|| panic!("{path}"));
        (vertex.kind_name().to_string(), vertex.kind_flags().endpoint)
    };
    // Members are endpoints; the other cabled pair is not in a domain and is not.
    assert!(kind("a/t").1 && kind("b/t").1, "members are endpoints");
    assert!(
        !kind("c/t").1 && !kind("d/t").1,
        "non-members are not endpoints"
    );
    assert_eq!(kind("a/t").0, kind("b/t").0);
    assert_ne!(kind("a/t").0, kind("c/t").0);
    let scope = graph.reachability_scope().unwrap();
    assert_eq!(scope.domain_count(), 1);
    let members: Vec<_> = scope
        .domain(0)
        .unwrap()
        .iter()
        .map(|&v| graph.vertex(v).unwrap().path().to_string())
        .collect();
    assert_eq!(members, ["a/t", "b/t"]);
}

/// Reject: one member of the domain is cut off. The failure is the same hop obligation, with the
/// same template, as a computer NIC that is cut off from its domain.
#[test]
fn a_cut_off_member_fails_with_the_template_of_a_cut_off_nic() {
    // Terminals: a and b are cabled; c is cabled only to d, which is not in the domain.
    let terminals = rejected(
        debug_specs(),
        DEBUG_DEVICES,
        &domain("rec", &["a/t", "b/t", "c/t"]),
    );
    assert!(
        terminals.contains("required terminals") && terminals.contains("are unreachable"),
        "{terminals}"
    );

    // NICs: h0 and h1 reach each other through one switch; h2 is cabled to another.
    let nic_design = r#"
(* blackbox, rt_spec = "fx.host.v1" *) module host(inout wire t); endmodule
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire [1:0] t); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
module design;
    wire h0, h1, h2;
    wire [1:0] s0, s2;
    host x0(.t(h0)); host x1(.t(h1)); host x2(.t(h2));
    sw w0(.t(s0)); sw w2(.t(s2));
    fiber f0(.a(h0), .b(s0[0]));
    fiber f1(.a(h1), .b(s0[1]));
    fiber f2(.a(h2), .b(s2[0]));
endmodule
"#;
    let nic_specs = vec![
        part("fx.host.v1", "computer", "eth", Some(0)),
        switch("fx.switch.v1"),
        cable("fx.fiber.v1", "eth"),
    ];
    let nics = rejected(
        nic_specs,
        nic_design,
        &domain("data", &["x0/t", "x1/t", "x2/t"]),
    );
    assert!(nics.contains("are unreachable"), "{nics}");
    assert_eq!(template(&terminals), template(&nics), "{terminals}\n{nics}");

    // A member that nothing is plugged into is a vertex all the same, as a NIC port is, so it
    // is unreachable with the same template, not unknown.
    let unplugged = rejected(
        debug_specs(),
        DEBUG_DEVICES,
        &domain("rec", &["a/t", "b/t", "e/t"]),
    );
    assert_eq!(template(&unplugged), template(&nics), "{unplugged}\n{nics}");
}

/// Reject, unchanged: a terminal in two domains.
#[test]
fn a_terminal_in_two_domains_is_rejected_as_for_nics() {
    let constraints = format!(
        "{}{}",
        domain("one", &["a/t", "b/t"]),
        domain("two", &["a/t", "c/t"])
    );
    let error = rejected(debug_specs(), DEBUG_DEVICES, &constraints);
    assert!(
        error.contains("overlapping reachability terminal"),
        "{error}"
    );
}

/// A terminal with no logical index is not required to be in a domain, while a logical
/// (indexed) network port still is.
#[test]
fn only_an_indexed_network_port_must_be_in_a_domain() {
    // Accept: the cabled pair c, d carries no index and is in no domain.
    accepted(
        debug_specs(),
        DEBUG_DEVICES,
        &domain("rec", &["a/t", "b/t"]),
    );

    // Reject: a computer's NIC (a logical port) outside every domain.
    let design = r#"
(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire t); endmodule
(* blackbox, rt_spec = "fx.link.v1" *) module link(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.host.v1" *) module host(inout wire t); endmodule
module design;
    wire ta, tb, th;
    dev a(.t(ta)); dev b(.t(tb)); host h(.t(th));
    link ab(.a(ta), .b(tb));
endmodule
"#;
    let mut specs = debug_specs();
    specs.push(part("fx.host.v1", "computer", "eth", Some(0)));
    let error = rejected(specs, design, &domain("rec", &["a/t", "b/t"]));
    assert!(
        error.contains("explicit reachability domains omit NIC terminals") && error.contains("h/t"),
        "{error}"
    );
}

/// Reject: a terminal inside a computer that the computer does not export is no face of any
/// part and no vertex of the graph, so it cannot be a member (a cable could not end there).
#[test]
fn a_pin_that_is_no_lowered_terminal_is_rejected() {
    let design = r#"
(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire t); endmodule
(* rt_spec = "fx.host.v1" *)
module host(inout wire t);
    wire x;
    dev inner(.t(x));
endmodule
module design;
    wire th;
    host h(.t(th));
endmodule
"#;
    let mut specs = debug_specs();
    specs.push(part("fx.host.v1", "computer", "eth", Some(0)));
    let error = rejected(specs, design, &domain("rec", &["h/t", "h/inner/t"]));
    assert!(
        error.contains("pin h/inner/t does not identify a lowered terminal"),
        "{error}"
    );
}

/// A domain may mix a NIC and a terminal that is no NIC; the NIC is still covered once.
#[test]
fn a_domain_may_mix_nics_and_other_terminals() {
    let design = r#"
(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire t); endmodule
(* blackbox, rt_spec = "fx.host.v1" *) module host(inout wire t); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.eth.dev.v1" *) module ethdev(inout wire t); endmodule
module design;
    wire h, e;
    host x(.t(h));
    ethdev y(.t(e));
    fiber f(.a(h), .b(e));
endmodule
"#;
    let specs = vec![
        part("fx.host.v1", "computer", "eth", Some(0)),
        part("fx.eth.dev.v1", "component", "eth", None),
        cable("fx.fiber.v1", "eth"),
        part("fx.dev.v1", "component", "jtag", None),
    ];
    let compiled = accepted(specs, design, &domain("mixed", &["x/t", "y/t"]));
    assert_eq!(
        compiled.fabric.required_reachability_domains["domain:mixed"],
        ["x/t", "y/t"]
    );
}

#[test]
fn scoped_domain_inside_device_sub_block_lifts_to_enclosing_device_port() {
    let mut chip = part("fx.chip.v1", "component", "eth", None);
    chip["interfaces"]["t"]["binding"]["terminals"] = json!(["t"]);
    let inner = part("fx.inner_dev.v1", "component", "eth", None);
    let mut server = part("fx.comp_server.v1", "computer", "eth", Some(0));
    server["interfaces"] = json!({
        "eth0": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["eth0"]},"required":true},
        "eth1": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["eth1"]},"required":true},
    });
    server["terminals"] = json!([
        {"id":"eth0","logical_index":0,"modes":["eth"],"connector":"LcDuplex",
         "export":{"instance":["b","u_chip"],"interface":"t","bit":0}},
        {"id":"eth1","logical_index":1,"modes":["eth"],"connector":"LcDuplex",
         "export":{"instance":["b","u_inner"],"interface":"t","bit":0}},
    ]);
    let mut sw = switch("fx.sw4.v1");
    sw["interfaces"]["t"]["binding"]["terminals"] = json!(["t0", "t1", "t2", "t3"]);
    sw["terminals"] = json!([
        {"id":"t0","modes":["eth"],"logical_index":0,"connector":"LcDuplex"},
        {"id":"t1","modes":["eth"],"logical_index":1,"connector":"LcDuplex"},
        {"id":"t2","modes":["eth"],"logical_index":2,"connector":"LcDuplex"},
        {"id":"t3","modes":["eth"],"logical_index":3,"connector":"LcDuplex"},
    ]);
    let specs = vec![chip, inner, server, sw, cable("fx.fiber.v1", "eth")];
    let design = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire t); endmodule
(* blackbox, rt_spec = "fx.inner_dev.v1" *) module inner_dev(inout wire t); endmodule
(* blackbox, rt_spec = "fx.sw4.v1" *) module sw4(inout wire [3:0] t); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
module sub_board(inout wire p0, inout wire p1);
    chip u_chip(.t(p0));
    inner_dev u_inner(.t(p1));
endmodule
(* rt_spec = "fx.comp_server.v1" *)
module server(inout wire eth0, inout wire eth1);
    sub_board b(.p0(eth0), .p1(eth1));
endmodule
module design;
    wire s0_0, s0_1, s1_0, s1_1;
    wire [3:0] sw_p;
    server s0(.eth0(s0_0), .eth1(s0_1));
    server s1(.eth0(s1_0), .eth1(s1_1));
    sw4 sw(.t(sw_p));
    fiber f0(.a(s0_0), .b(sw_p[0]));
    fiber f1(.a(s0_1), .b(sw_p[1]));
    fiber f2(.a(s1_0), .b(sw_p[2]));
    fiber f3(.a(s1_1), .b(sw_p[3]));
endmodule
"#;
    // Case A: root/enclosing domain includes sub_board:sub_dom across both servers.
    let included_tcl = r#"
current_block sub_board {
    set d [create_network_domain sub_dom]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins u_chip/t] [get_pins u_inner/t]] $d
}
current_block design {
    set f [create_network_domain fabric]
    set_property RT_REACHABILITY_TERMINALS [concat [get_domains s0/b:sub_dom] [get_domains s1/b:sub_dom]] $f
}
"#;
    let compiled = accepted(specs.clone(), design, included_tcl);
    assert_eq!(
        compiled.fabric.required_reachability_domains["domain:%3Afabric"],
        ["s0/eth0", "s0/eth1", "s1/eth0", "s1/eth1"]
    );

    // Case B: standalone scoped claim inside sub_board (not included by design).
    let design_b = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire t); endmodule
(* blackbox, rt_spec = "fx.inner_dev.v1" *) module inner_dev(inout wire t); endmodule
(* blackbox, rt_spec = "fx.sw4.v1" *) module sw4(inout wire [3:0] t); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
module sub_board(inout wire p0, inout wire p1);
    chip u_chip(.t(p0));
    inner_dev u_inner(.t(p1));
endmodule
(* rt_spec = "fx.comp_server.v1" *)
module server(inout wire eth0, inout wire eth1);
    sub_board b(.p0(eth0), .p1(eth1));
endmodule
module design;
    wire s0_0, s0_1, s1_0, s1_1;
    wire [3:0] sw_a, sw_b;
    server s0(.eth0(s0_0), .eth1(s0_1));
    server s1(.eth0(s1_0), .eth1(s1_1));
    sw4 swa(.t(sw_a));
    sw4 swb(.t(sw_b));
    fiber f0(.a(s0_0), .b(sw_a[0]));
    fiber f1(.a(s0_1), .b(sw_a[1]));
    fiber f2(.a(s1_0), .b(sw_b[0]));
    fiber f3(.a(s1_1), .b(sw_b[1]));
endmodule
"#;
    let standalone_tcl = r#"
current_block sub_board {
    set d [create_network_domain sub_dom]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins u_chip/t] [get_pins u_inner/t]] $d
}
"#;
    let compiled = accepted(specs, design_b, standalone_tcl);
    assert_eq!(
        compiled.fabric.required_reachability_domains["domain:s0%2Fb%3Asub_dom"],
        ["s0/eth0", "s0/eth1"]
    );
    assert_eq!(
        compiled.fabric.required_reachability_domains["domain:s1%2Fb%3Asub_dom"],
        ["s1/eth0", "s1/eth1"]
    );
}

#[test]
fn sub_block_inside_composite_device_reports_unlowered_pin_cleanly() {
    let mut chip = part("fx.chip.v1", "component", "eth", None);
    chip["interfaces"]["t"]["binding"]["terminals"] = json!(["t"]);
    let inner = part("fx.inner_dev.v1", "component", "eth", None);
    let mut server = part("fx.comp_server.v1", "computer", "eth", Some(0));
    server["interfaces"] = json!({
        "eth0": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["eth0"]},"required":true},
    });
    server["terminals"] = json!([
        {"id":"eth0","logical_index":0,"modes":["eth"],"connector":"LcDuplex",
         "export":{"instance":["b","u_chip"],"interface":"t","bit":0}},
    ]);
    let specs_dev = vec![
        chip,
        inner,
        server.clone(),
        switch("fx.sw2.v1"),
        cable("fx.fiber.v1", "eth"),
    ];
    let design_dev = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire t); endmodule
(* blackbox, rt_spec = "fx.inner_dev.v1" *) module inner_dev(inout wire t); endmodule
(* blackbox, rt_spec = "fx.sw2.v1" *) module sw2(inout wire [1:0] t); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
module sub_board(inout wire p0);
    wire p_unused;
    chip u_chip(.t(p0));
    inner_dev u_unused(.t(p_unused));
endmodule
(* rt_spec = "fx.comp_server.v1" *)
module server(inout wire eth0);
    sub_board b(.p0(eth0));
endmodule
module design;
    wire s0_0, s1_0;
    wire [1:0] sw_p;
    server s0(.eth0(s0_0));
    server s1(.eth0(s1_0));
    sw2 sw(.t(sw_p));
    fiber f0(.a(s0_0), .b(sw_p[0]));
    fiber f1(.a(s1_0), .b(sw_p[1]));
endmodule
"#;
    let tcl_dev = r#"
current_block sub_board {
    set d [create_network_domain sub_dom]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins u_chip/t] [get_pins u_unused/t]] $d
}
"#;
    let err = compile(specs_dev, design_dev, tcl_dev).unwrap_err();
    assert!(
        !fabric_engine::build::uncomposed::is_uncomposed(&err),
        "uncabled sub-block pin must not report Uncomposed: {err:#}"
    );
    let msg = format!("{err:#}");
    assert!(
        msg.contains("s0/b/u_unused/t"),
        "must report unlowered sub-block pin s0/b/u_unused/t cleanly, got: {msg}"
    );

    // Mixed switch-port cabling across placements of a non-device block refuses composition
    // per RT-ARCH-1044.
    let mut host = part("fx.host.v1", "computer", "eth", Some(0));
    host["interfaces"]["t"]["binding"]["terminals"] = json!(["t"]);
    let specs_mix = vec![host, switch("fx.sw2.v1"), cable("fx.fiber.v1", "eth")];
    let design_mix = r#"
(* blackbox, rt_spec = "fx.host.v1" *) module host(inout wire t); endmodule
(* blackbox, rt_spec = "fx.sw2.v1" *) module sw2(inout wire [1:0] t); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
module tray(inout wire up);
    wire h_w;
    wire [1:0] sw_w;
    host h(.t(h_w));
    sw2 sw(.t(sw_w));
    fiber inner(.a(h_w), .b(sw_w[0]));
    assign up = sw_w[1];
endmodule
module design;
    wire u_a, u_b, h_far;
    tray rack_a(.up(u_a));
    tray rack_b(.up(u_b));
    host far(.t(h_far));
    fiber ext_a(.a(u_a), .b(h_far));
endmodule
"#;
    let tcl_mix = r#"
current_block tray {
    set d [create_network_domain dom]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins h/t] [get_pins {sw/t[1]}]] $d
}
current_block design {
    set f [create_network_domain fabric]
    set_property RT_REACHABILITY_TERMINALS [concat [get_domains rack_a:dom] [get_domains rack_b:dom] [get_pins far/t]] $f
}
"#;
    let err = compile(specs_mix, design_mix, tcl_mix).unwrap_err();
    assert!(
        fabric_engine::build::uncomposed::is_uncomposed(&err),
        "mixed switch-port cabling across placements must return Uncomposed: {err:#}"
    );
    let msg = format!("{err:#}");
    assert!(
        msg.contains("cabled in only some placements of its block"),
        "expected mixed switch-port Uncomposed message, got: {msg}"
    );
}
