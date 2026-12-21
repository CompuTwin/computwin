#![cfg(feature = "verilog")]
//! RT-ARCH-760: lowering helpers validate a cached binding once, and look instances, terminals
//! and inventory children up through an index built once instead of scanning per instance,
//! per owner or per request.
//!
//! The independent oracle is the design itself. `REQUESTS` link requests sit between
//! `2 * REQUESTS` servers of one module type, so a per-instance or per-request rescan costs a
//! multiple of the instance count, and the one-pass build costs at most the instance count.
use fabric_engine::verilog_scan_counts as counts;
use serde_json::{json, Value};
use std::{fmt::Write as _, fs, path::Path};

const REQUESTS: usize = 24;
const STOCK_A: &str = "example.stock-a.v1";
const STOCK_B: &str = "example.stock-b.v1";

fn specifications() -> Value {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct/devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(source).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let fiber = components.pop().unwrap();
    assert_eq!(fiber["id"], "example.fiber.v1");
    for (id, length) in [(STOCK_A, 5000), (STOCK_B, 9000)] {
        let mut cable = fiber.clone();
        cable["id"] = json!(id);
        cable["facts"]["length"]["value"]["literal"] = json!(length);
        components.push(cable);
    }
    components.push(json!({
        "id": "example.link.v1", "revision": "1", "kind": "link_request",
        "source": {"title": "Logical connection request", "reference": "fixture", "revision": "1"},
        "interfaces": {
            "a": {"direction": "inout", "granularity": "link",
                  "binding": {"kind": "fixed", "terminals": ["a"]}, "required": true},
            "b": {"direction": "inout", "granularity": "link",
                  "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true}
        },
        "terminals": [{"id": "a", "modes": []}, {"id": "b", "modes": []}],
        "modes": []
    }));
    components.push(json!({
        "id":"example.site.v1","revision":"1","kind":"datacenter",
        "source":{"title":"Explicit configured geometry","reference":"fixture","revision":"1"},
        "physical_context":{
            "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},
            "pathways":[],
            "route_policies":[{"id":"fixed","objective":"manual"}]
        }
    }));
    specs
}

/// `REQUESTS` request cells, each between its own two servers; returns the elaborated instance
/// count (the site, the servers and the requests).
fn lower_requests() -> (crate::phys::PhysicalTestBuild, usize) {
    let mut hdl = String::from(
        "(* blackbox, rt_spec = \"example.server.v1\" *)\nmodule server(inout wire uplink); endmodule\n\
         (* blackbox, rt_spec = \"example.link.v1\" *)\nmodule link(inout wire a, b); endmodule\n\
         (* rt_spec = \"example.site.v1\" *) module site;\n",
    );
    let mut script = String::new();
    for i in 0..REQUESTS {
        writeln!(
            hdl,
            "    wire l{i}, r{i}; server left{i}(.uplink(l{i})); server right{i}(.uplink(r{i})); \
             link link{i}(.a(l{i}), .b(r{i}));"
        )
        .unwrap();
        writeln!(
            script,
            "set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/left{i}/uplink]\n\
             set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/right{i}/uplink]\n\
             set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/link{i}]"
        )
        .unwrap();
    }
    hdl.push_str("endmodule\nmodule design; site site(); endmodule\n");
    let specs = specifications();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), hdl).unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
               "specifications":["devices.json"],"constraints":["constraints.tcl"],
               "parameters":{},"parameter_domains":{},"objectives":[]})
        .to_string(),
    )
    .unwrap();
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    (compiled, 1 + 3 * REQUESTS)
}

fn realized_request_count(compiled: &crate::phys::PhysicalTestBuild) -> usize {
    compiled
        .producer_fact("link_requests")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let count: usize = row["count"].as_str().unwrap().parse().unwrap();
            count * row["fact"]["realizations"].as_array().unwrap().len()
        })
        .sum()
}

#[test]
fn a_cached_binding_is_validated_once_per_module_type() {
    let before = counts::specification_validations();
    let (compiled, instances) = lower_requests();
    let validations = counts::specification_validations() - before;
    assert_eq!(realized_request_count(&compiled), REQUESTS);
    // Module types with a specification: site, server and link request.
    let lowerings = compiled.resolution().candidates.len().max(1);
    assert!(
        validations <= 3 * lowerings,
        "{validations} validations for {instances} instances in {lowerings} candidate lowerings"
    );
}

#[test]
fn link_requests_share_one_instance_index_and_one_bind_per_stock() {
    let before = (
        counts::link_request_instance_canonicalizations(),
        counts::link_request_binds(),
    );
    let (compiled, instances) = lower_requests();
    let canonicalized = counts::link_request_instance_canonicalizations() - before.0;
    let binds = counts::link_request_binds() - before.1;
    assert_eq!(realized_request_count(&compiled), REQUESTS);
    // Every request picks the first canonical stock, so one (stock, module type) bind serves
    // all of them; the instance index is one pass per lowering.
    let lowerings = compiled.resolution().candidates.len().max(1);
    assert!(
        canonicalized <= instances * lowerings,
        "{canonicalized} canonicalizations for {instances} instances in {lowerings} lowerings"
    );
    assert!(
        binds <= lowerings,
        "{binds} binds for {REQUESTS} requests in {lowerings} lowerings"
    );
}

#[test]
fn declared_inventory_is_counted_in_one_pass() {
    let design = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/riscv-datacenter/design.v");
    let before = counts::inventory_scan_steps();
    let compiled = crate::phys::build(&design).unwrap();
    let steps = counts::inventory_scan_steps() - before;
    let components = compiled.components.len();
    assert!(
        compiled.checks.terms > 0 && compiled.checks.terms < components,
        "physical build folds repeated definitions: {} terms vs {components} instances",
        compiled.checks.terms
    );
    assert!(
        steps <= 4 * components,
        "{steps} scan steps for {components} components"
    );
}
