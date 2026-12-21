#![cfg(feature = "verilog")]
//! RT-ARCH-121/122: specification-level port breakouts lower natively.
//!
//! A computer or switch `breakout` names one parent terminal and its branch
//! terminals. The parent and its branches are mutually exclusive physical uses,
//! a declared capacity partition must agree with the branch map, and the
//! configured branch links must fit the parent's protocol and rate. Every fact
//! below is an illustrative fixture fact, not a vendor product claim.
use serde_json::{json, Value};
use std::fs;

const LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.breakout_leaf.v1" *)
module leaf_switch(inout wire p0, inout wire p1, inout wire [3:0] b0, inout wire [3:0] b1); endmodule
(* blackbox, rt_spec = "fixture.server100.v1" *)
module server100(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.server200.v1" *)
module server200(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.server400.v1" *)
module server400(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.server_ib100.v1" *)
module server_ib100(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.fiber100.v1" *)
module fiber100(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.fiber200.v1" *)
module fiber200(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.fiber400.v1" *)
module fiber400(inout wire a, b); endmodule
(* blackbox, rt_spec = "fixture.fiber_ib100.v1" *)
module fiber_ib100(inout wire a, b); endmodule
"#;

/// Four 100G hosts on cage 0's branches; one 400G host on cage 1's parent.
const BASELINE: &str = r#"
module design;
    wire [3:0] host, port;
    wire big_host, big_port;
    leaf_switch leaf(.p1(big_port), .b0(port));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: hosts
        server100 server(.uplink(host[i]));
        fiber100 cable(.a(host[i]), .b(port[i]));
    end endgenerate
    server400 big(.uplink(big_host));
    fiber400 big_cable(.a(big_host), .b(big_port));
endmodule
"#;

fn mode(id: &str, protocol: &str, gbps: u64) -> Value {
    json!({"id": id, "protocol": protocol, "rate_bps": {"literal": gbps * 1_000_000_000}})
}

fn source() -> Value {
    json!({"title": "Illustrative breakout fixture", "reference": "fixture", "revision": "1"})
}

fn link(terminals: &[&str], required: bool) -> Value {
    json!({"direction": "inout", "granularity": "link",
           "binding": {"kind": "fixed", "terminals": terminals}, "required": required})
}

fn all_modes() -> Vec<Value> {
    vec![
        mode("eth100", "ethernet", 100),
        mode("eth200", "ethernet", 200),
        mode("eth400", "ethernet", 400),
        mode("eth800", "ethernet", 800),
        mode("ib100", "infiniband", 100),
    ]
}

fn leaf() -> Value {
    let mut terminals = Vec::new();
    let mut index = 0;
    for cage in 0..2 {
        terminals.push(json!({"id": format!("p{cage}"), "logical_index": index,
            "modes": ["eth400"], "connector": "LcDuplex"}));
        index += 1;
        for branch in 0..4 {
            terminals.push(
                json!({"id": format!("p{cage}_{branch}"), "logical_index": index,
                "modes": ["eth100"], "connector": "LcDuplex"}),
            );
            index += 1;
        }
    }
    let branches =
        |cage: usize| -> Vec<String> { (0..4).map(|b| format!("p{cage}_{b}")).collect() };
    let b0: Vec<&str> = ["p0_0", "p0_1", "p0_2", "p0_3"].to_vec();
    let b1: Vec<&str> = ["p1_0", "p1_1", "p1_2", "p1_3"].to_vec();
    json!({
        "id": "fixture.breakout_leaf.v1", "revision": "1", "kind": "switch",
        "switch_tier": "leaf", "source": source(),
        "interfaces": {"p0": link(&["p0"], false), "p1": link(&["p1"], false),
                       "b0": link(&b0, false), "b1": link(&b1, false)},
        "terminals": terminals,
        "modes": all_modes(),
        "breakouts": [
            {"id": "cage0", "upstream": "p0", "downstream": branches(0)},
            {"id": "cage1", "upstream": "p1", "downstream": branches(1)}
        ],
        "port_capacity_partitions": [{
            "id": "cage0_capacity", "form_factor": "QSFP-DD", "capacity_bps": 400_000_000_000u64,
            "slices": branches(0).iter().map(|t| json!({"terminal": t, "capacity_bps": 100_000_000_000u64})).collect::<Vec<_>>(),
            "lane_mapping_unknown": "fixture conductor map is not modeled"
        }],
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn server(id: &str, mode_id: &str) -> Value {
    json!({
        "id": id, "revision": "1", "kind": "computer", "source": source(),
        "interfaces": {"uplink": link(&["nic0"], true)},
        "terminals": [{"id": "nic0", "logical_index": 0, "modes": [mode_id], "connector": "LcDuplex"}],
        "modes": all_modes(),
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn fiber(id: &str, mode_id: &str) -> Value {
    json!({
        "id": id, "revision": "1", "kind": "cable", "source": source(),
        "interfaces": {"a": link(&["a"], true), "b": link(&["b"], true)},
        "terminals": [{"id": "a", "modes": [mode_id], "connector": "LcDuplex"},
                      {"id": "b", "modes": [mode_id], "connector": "LcDuplex"}],
        "modes": all_modes(),
        "cable": {"medium": "fiber", "positions": {"literal": 2}},
        "facts": {"length": {"value": {"literal": 3000}, "unit": "millimeters"}}
    })
}

fn specifications() -> Value {
    json!({"format": "computwin.specifications.v1", "components": [
        leaf(),
        server("fixture.server100.v1", "eth100"),
        server("fixture.server200.v1", "eth200"),
        server("fixture.server400.v1", "eth400"),
        server("fixture.server_ib100.v1", "ib100"),
        fiber("fixture.fiber100.v1", "eth100"),
        fiber("fixture.fiber200.v1", "eth200"),
        fiber("fixture.fiber400.v1", "eth400"),
        fiber("fixture.fiber_ib100.v1", "ib100"),
    ]})
}

fn component<'a>(specs: &'a mut Value, id: &str) -> &'a mut Value {
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap()
}

fn compile(
    body: &str,
    change: impl FnOnce(&mut Value),
) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    let dir = tempfile::tempdir().unwrap();
    let mut specs = specifications();
    change(&mut specs);
    // Every variant is a schema-valid specification; native lowering owns the decision.
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
        .expect("fixture specification must load");
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), format!("{LIBRARY}{body}")).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    crate::phys::build(&dir.path().join("design.v"))
}

fn rejects(body: &str, change: impl FnOnce(&mut Value), expected: &str) {
    let error = match compile(body, change) {
        Ok(_) => panic!("native lowering accepted a breakout that must reject: {expected}"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error}"
    );
}

fn endpoints(model: &crate::phys::PhysicalTestBuild) -> Vec<(String, String, Vec<String>)> {
    let mut result: Vec<_> = model
        .fabric
        .connections
        .iter()
        .map(|c| {
            let (a, b) = if c.src_path <= c.dst_path {
                (c.src_path.clone(), c.dst_path.clone())
            } else {
                (c.dst_path.clone(), c.src_path.clone())
            };
            (a, b, c.segment_cable_ids.clone())
        })
        .collect();
    result.sort();
    result
}

#[test]
fn device_breakout_lowers_parent_and_branch_ports_with_exclusive_occupancy() {
    let model = compile(BASELINE, |_| {})
        .unwrap_or_else(|error| panic!("a consistent device breakout must lower: {error:#}"));
    // Independent oracle: every configured terminal is one native port, in
    // logical-index order, and parent/branch identities stay distinct.
    let leaf = model
        .fabric
        .switches
        .iter()
        .find(|s| s.path == "leaf")
        .expect("leaf switch");
    let ports: Vec<_> = leaf.ports.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        ports,
        [
            "leaf/p0",
            "leaf/p0_0",
            "leaf/p0_1",
            "leaf/p0_2",
            "leaf/p0_3",
            "leaf/p1",
            "leaf/p1_0",
            "leaf/p1_1",
            "leaf/p1_2",
            "leaf/p1_3"
        ]
    );
    let mut expected: Vec<(String, String, Vec<String>)> = (0..4)
        .map(|i| {
            (
                format!("hosts[{i}]/server/nic0"),
                format!("leaf/p0_{i}"),
                vec![format!("hosts[{i}]/cable")],
            )
        })
        .collect();
    expected.push((
        "big/nic0".into(),
        "leaf/p1".into(),
        vec!["big_cable".into()],
    ));
    expected.sort();
    assert_eq!(endpoints(&model), expected);
    let link_configurations = model.link_configurations();
    for i in 0..4 {
        let cable = &link_configurations[&format!("hosts[{i}]/cable")];
        assert_eq!(cable.rate_bps, Some(100_000_000_000));
    }
    assert_eq!(
        link_configurations["big_cable"].rate_bps,
        Some(400_000_000_000)
    );
    // The agreeing capacity partition is projected unchanged onto native terminals.
    let partitions = &model.fabric.device_hardware_facts["leaf"].port_capacity_partitions;
    assert_eq!(partitions.len(), 1);
    assert_eq!(partitions[0].id, "leaf/cage0_capacity");
    assert_eq!(
        partitions[0]
            .slices
            .iter()
            .map(|s| s.terminal.as_str())
            .collect::<Vec<_>>(),
        ["leaf/p0_0", "leaf/p0_1", "leaf/p0_2", "leaf/p0_3"]
    );

    // Persisted archive round-trips and rejects tampered specification breakouts/connections.
    model.assert_round_trip();
    let copy = model.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let changed = db
            .execute(
                "UPDATE component_specification SET value = replace(value, 'p0_0', 'p0_9') WHERE value LIKE '%p0_0%'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    assert!(crate::phys::reopen_archive(copy.path()).is_err());
}

#[test]
fn port_slices_check_only_modes_the_cable_admits() {
    let dir = tempfile::tempdir().unwrap();
    let mut specs = specifications();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), format!("{LIBRARY}{BASELINE}")).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    let path = dir.path().join("design.v");
    let built = crate::phys::build(&path).unwrap();
    assert_eq!(built.fabric.connections.len(), 5);
    assert_eq!(
        built.fabric.device_hardware_facts["leaf"].port_capacity_partitions[0]
            .slices
            .len(),
        4
    );

    let partition =
        &mut component(&mut specs, "fixture.breakout_leaf.v1")["port_capacity_partitions"][0];
    partition["slices"][0]["capacity_bps"] = json!(50_000_000_000u64);
    partition["slices"][1]["capacity_bps"] = json!(150_000_000_000u64);
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let error = match crate::phys::build(&path) {
        Ok(_) => panic!("excessive slice mode rate must reject"),
        Err(error) => error,
    };
    let text = format!("{error:#}");
    assert!(
        text.contains("port capacity slice p0_0 has unknown or excessive mode rate"),
        "{text}"
    );
}

#[test]
fn breakout_rejects_simultaneous_parent_and_branch_use() {
    let body = BASELINE.replace(
        "leaf_switch leaf(.p1(big_port), .b0(port));",
        "leaf_switch leaf(.p0(extra_port), .p1(big_port), .b0(port));\n    \
         wire extra_host, extra_port;\n    \
         server400 extra(.uplink(extra_host));\n    \
         fiber400 extra_cable(.a(extra_host), .b(extra_port));",
    );
    rejects(&body, |_| {}, "simultaneously");
}

#[test]
fn breakout_rejects_oversubscribed_branches() {
    let widen = |specs: &mut Value| {
        let leaf = component(specs, "fixture.breakout_leaf.v1");
        for terminal in leaf["terminals"].as_array_mut().unwrap() {
            if terminal["id"].as_str().unwrap().starts_with("p0_") {
                terminal["modes"] = json!(["eth100", "eth200"]);
            }
        }
        // A 200G branch mode cannot fit a 100G slice; this variant has no partition.
        leaf["port_capacity_partitions"] = json!([]);
    };
    let at_200 = |count: usize| {
        let mut body = BASELINE.to_owned();
        body = body.replace(
            "for (i = 0; i < 4; i = i + 1) begin: hosts",
            &format!("for (i = 0; i < {count}; i = i + 1) begin: hosts"),
        );
        body = body.replace("server100 server", "server200 server");
        body = body.replace("fiber100 cable", "fiber200 cable");
        body
    };
    // Control: 2 x 200G exactly fills the 400G parent.
    let model = compile(&at_200(2), widen)
        .unwrap_or_else(|error| panic!("2 x 200G branches fit a 400G parent: {error:#}"));
    assert_eq!(
        model.link_configurations()["hosts[0]/cable"].rate_bps,
        Some(200_000_000_000)
    );
    // Mutation: 3 x 200G configured branches exceed the 400G parent.
    rejects(&at_200(3), widen, "over-subscribes upstream p0");
}

#[test]
fn breakout_rejects_branch_protocol_unsupported_by_parent() {
    let body = BASELINE
        .replace("server100 server", "server_ib100 server")
        .replace("fiber100 cable", "fiber_ib100 cable");
    rejects(
        &body,
        |specs| {
            let leaf = component(specs, "fixture.breakout_leaf.v1");
            for terminal in leaf["terminals"].as_array_mut().unwrap() {
                if terminal["id"].as_str().unwrap().starts_with("p0_") {
                    terminal["modes"] = json!(["eth100", "ib100"]);
                }
            }
        },
        "which upstream p0 does not support",
    );
}

#[test]
fn breakout_rejects_partition_with_wrong_branch_map() {
    rejects(
        BASELINE,
        |specs| {
            let leaf = component(specs, "fixture.breakout_leaf.v1");
            let slices = leaf["port_capacity_partitions"][0]["slices"]
                .as_array_mut()
                .unwrap();
            slices.swap(0, 1);
        },
        "disagrees with port capacity partition cage0_capacity",
    );
    rejects(
        BASELINE,
        |specs| {
            let leaf = component(specs, "fixture.breakout_leaf.v1");
            for terminal in leaf["terminals"].as_array_mut().unwrap() {
                if terminal["id"] == "p0" {
                    terminal["modes"] = json!(["eth800"]);
                }
            }
        },
        "partition cage0_capacity capacity 400000000000 differs from upstream p0",
    );
}

#[test]
fn breakout_cable_without_an_explicit_assembly_map_fails_closed() {
    // GraphIR and native cables join exactly two equal connector ends per
    // mate key. A cable breakout is a typed RT-ARCH-105 harness assembly
    // (tests/verilog_cable_assemblies.rs) and needs an authored strand map;
    // none is ever derived from lane order.
    rejects(
        BASELINE,
        |specs| {
            let cable = component(specs, "fixture.fiber100.v1");
            cable["breakouts"] = json!([{"id": "fan", "upstream": "a", "downstream": ["b"]}]);
        },
        "requires an explicit assembly strand map",
    );
}
