#![cfg(feature = "verilog")]
//! RT-ARCH-122 / RT-ARCH-105 schema 2: a passive direct-attach copper harness
//! lowers to one typed copper cable assembly whose legs come only from the
//! sourced electrical contact catalog.
//!
//! The fixture is illustrative, not a vendor product claim: one 8-lane cage
//! (QSFP-DD or OSFP, no optic installed) breaks out through a passive DAC to two
//! 4-lane QSFP56 cages. Catalog convention: electrical lane j of an n-lane
//! connector is differential pairs (j, n+j), Tx first, from the cited MSA pin
//! tables. A DAC wires near Tx to far Rx. The authored strand map is the product
//! wiring; the expected legs below are hand-written from it.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;

const LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.dac_spine.v1" *)
module dac_spine(inout wire [7:0] f0); endmodule
(* blackbox, rt_spec = "fixture.dac_leaf.v1" *)
module dac_leaf(inout wire [3:0] f0); endmodule
(* blackbox, rt_spec = "fixture.dac_8_2x4.v1" *)
module dac_8_2x4(inout wire [7:0] a, inout wire [3:0] b, inout wire [3:0] c); endmodule
"#;

const DESIGN: &str = r#"
module design;
    wire [7:0] face;
    wire [3:0] l0f, l1f;
    dac_spine spine(.f0(face));
    dac_leaf leaf0(.f0(l0f));
    dac_leaf leaf1(.f0(l1f));
    dac_8_2x4 harness(.a(face), .b(l0f), .c(l1f));
endmodule
"#;

fn source() -> Value {
    json!({"title": "Illustrative copper harness fixture", "reference": "fixture", "revision": "1"})
}

fn modes() -> Value {
    json!([{"id": "eth50", "protocol": "ethernet",
            "rate_bps": {"literal": 50_000_000_000u64}, "lanes": {"literal": 1}}])
}

fn interface(terminals: &[String], required: bool) -> Value {
    json!({"direction": "inout", "granularity": "lane",
           "binding": {"kind": "fixed", "terminals": terminals}, "required": required})
}

fn names(prefix: &str, count: usize) -> Vec<String> {
    (0..count).map(|i| format!("{prefix}{i}")).collect()
}

/// A switch whose one face is a bare cage: no transceiver is installed.
fn switch(id: &str, tier: &str, connector: &str, lanes: usize, form_factor: &str) -> Value {
    let terminals = names("l", lanes);
    json!({
        "id": id, "revision": "1", "kind": "switch", "switch_tier": tier,
        "source": source(),
        "interfaces": {"f0": interface(&terminals, false)},
        "terminals": terminals.iter().enumerate().map(|(i, t)| json!({
            "id": t, "logical_index": i, "modes": ["eth50"], "connector": connector,
            "lane_group": "face0"})).collect::<Vec<_>>(),
        "lane_groups": [{"id": "face0", "terminals": terminals}],
        "modes": modes(),
        "port_capacity_partitions": [{
            "id": "cage0", "form_factor": form_factor,
            "capacity_bps": 50_000_000_000u64 * lanes as u64,
            "slices": terminals.iter().map(|t| json!({"terminal": t, "capacity_bps": 50_000_000_000u64})).collect::<Vec<_>>(),
            "lane_mapping_unknown": "fixture electrical lane map is not modeled"}],
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn strand(a: (&str, u16), b: (&str, u16)) -> Value {
    json!({"a": {"terminal": a.0, "position": a.1}, "b": {"terminal": b.0, "position": b.1}})
}

type Route = fn(u16) -> (&'static str, u16);

fn straight(j: u16) -> (&'static str, u16) {
    if j < 4 {
        ("b", j)
    } else {
        ("c", j - 4)
    }
}

/// Even lanes to one leaf, odd lanes to the other.
fn interleaved(j: u16) -> (&'static str, u16) {
    (if j % 2 == 0 { "b" } else { "c" }, j / 2)
}

/// Near Tx j (pair j) reaches far Rx k (pair 4+k); near Rx j (pair 8+j) reaches
/// far Tx k (pair k).
fn harness(common: &str, route: Route) -> Value {
    let a = names("a", 8);
    let (b, c) = (names("b", 4), names("c", 4));
    let mut terminals: Vec<Value> = a
        .iter()
        .map(|t| json!({"id": t, "modes": ["eth50"], "connector": common, "lane_group": "a"}))
        .collect();
    for (group, ids) in [("b", &b), ("c", &c)] {
        terminals.extend(ids.iter().map(
            |t| json!({"id": t, "modes": ["eth50"], "connector": "Qsfp", "lane_group": group}),
        ));
    }
    let mut strands = Vec::new();
    for j in 0..8u16 {
        let (face, k) = route(j);
        strands.push(strand(("a", j), (face, 4 + k)));
        strands.push(strand(("a", 8 + j), (face, k)));
    }
    let breakouts: Vec<Value> = (0..8u16)
        .map(|j| {
            let (face, k) = route(j);
            json!({"id": format!("leg{j}"), "upstream": format!("a{j}"),
                   "downstream": [format!("{face}{k}")]})
        })
        .collect();
    json!({
        "id": "fixture.dac_8_2x4.v1", "revision": "1", "kind": "cable", "source": source(),
        "part_number": "FIXTURE-DAC-8-2X4",
        "interfaces": {"a": interface(&a, true), "b": interface(&b, true),
                       "c": interface(&c, true)},
        "terminals": terminals,
        "lane_groups": [{"id": "a", "terminals": a}, {"id": "b", "terminals": b},
                        {"id": "c", "terminals": c}],
        "breakouts": breakouts,
        "modes": modes(),
        "cable": {"medium": "copper", "positions": {"literal": 16},
                  "assembly": {"strands": strands}},
        "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
    })
}

fn specifications(common: &str, form_factor: &str, route: Route) -> Value {
    json!({"format": "computwin.specifications.v1", "components": [
        switch("fixture.dac_spine.v1", "spine", common, 8, form_factor),
        switch("fixture.dac_leaf.v1", "leaf", "Qsfp", 4, "QSFP56"),
        harness(common, route),
    ]})
}

fn compile(specs: Value) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), format!("{LIBRARY}{DESIGN}")).unwrap();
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

fn rejects(specs: Value, expected: &str) {
    let error = match compile(specs) {
        Ok(_) => panic!("native lowering accepted a harness that must reject: {expected}"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error}"
    );
}

fn legs(model: &crate::phys::PhysicalTestBuild) -> BTreeSet<(String, String)> {
    model
        .fabric
        .connections
        .iter()
        .map(|c| (c.src_path.clone(), c.dst_path.clone()))
        .collect()
}

fn oracle(route: Route) -> BTreeSet<(String, String)> {
    (0..8u16)
        .map(|j| {
            let (face, k) = route(j);
            let leaf = if face == "b" { "leaf0" } else { "leaf1" };
            (format!("spine/l{j}"), format!("{leaf}/l{k}"))
        })
        .collect()
}

#[test]
fn qsfp_dd_dac_breakout_lowers_one_copper_assembly_with_crossed_lane_legs() {
    for route in [straight as Route, interleaved] {
        let model = compile(specifications("QsfpDd", "QSFP-DD", route)).unwrap();
        assert_eq!(legs(&model), oracle(route));
        assert!(model.fabric.connections.iter().all(|c| {
            c.medium == fabric_model::CableMedium::Copper
                && c.positions == 2
                && c.length_nm.unwrap().nm() == 2000000000
                && c.segment_cable_ids == ["harness"]
        }));
        let assembly = &model.fabric.cable_assemblies[0];
        assert_eq!(assembly.medium, fabric_model::CableMedium::Copper);
        assert_eq!(assembly.schema_version, 1);
        assert!(model
            .fabric
            .connectors
            .iter()
            .all(|c| c.authored_cable_id.as_deref() != Some("harness")));
        let derived = assembly
            .active_legs(
                &fabric_model::breakout::CheckedConnectorCatalog::select_builtin().unwrap(),
            )
            .unwrap();
        assert_eq!(derived.len(), 8);
        assert!(derived.iter().all(|leg| leg.crossed));
        // Persisted reopen is exact.
        model.assert_round_trip();
    }
}

#[test]
fn osfp_dac_breakout_follows_the_cited_lane_grouping() {
    let model = compile(specifications("Osfp", "OSFP", straight)).unwrap();
    assert_eq!(legs(&model), oracle(straight));
    rejects(
        specifications("Osfp", "OSFP", interleaved),
        "is not a lane grouping of OSFP Module Specification 5.22 15.4 Table 15-3",
    );
}

#[test]
fn unsourced_copper_connectors_and_mismatched_cages_are_rejected() {
    // OSFP-XD is identified by SFF-8024 but has no catalogued contact list.
    rejects(
        specifications("OsfpXd", "OSFP-XD", straight),
        "OsfpXd has a citation gap",
    );
    // The cage connector must be the cited cage of its partition form factor.
    rejects(
        specifications("QsfpDd", "OSFP", straight),
        "every lane face requires an installed transceiver or a sourced electrical cage connector",
    );
    // A copper harness on optical spellings is not catalogued electrically.
    let mut specs = specifications("QsfpDd", "QSFP-DD", straight);
    specs["components"][2]["cable"]["medium"] = json!("backplane");
    rejects(specs, "unknown variant `backplane`");
    // A bare optical face still needs its installed transceiver.
    let mut specs = specifications("QsfpDd", "QSFP-DD", straight);
    for terminal in specs["components"][0]["terminals"].as_array_mut().unwrap() {
        terminal["connector"] = json!("Mpo16");
    }
    rejects(specs, "every lane face requires an installed transceiver");
    // The specification layer pins the cited lane count of a cage connector.
    let mut specs = specifications("QsfpDd", "QSFP-DD", straight);
    let leaf = &mut specs["components"][1];
    leaf["terminals"].as_array_mut().unwrap().pop();
    leaf["lane_groups"][0]["terminals"]
        .as_array_mut()
        .unwrap()
        .pop();
    leaf["interfaces"]["f0"]["binding"]["terminals"]
        .as_array_mut()
        .unwrap()
        .pop();
    leaf["port_capacity_partitions"][0]["slices"]
        .as_array_mut()
        .unwrap()
        .pop();
    leaf["port_capacity_partitions"][0]["capacity_bps"] = json!(150_000_000_000u64);
    rejects(
        specs,
        "lane group face0 has 3 lanes but electrical connector Qsfp carries 4",
    );
}

/// Guard (RT-ARCH-766): the built-in catalog now holds electrical cage
/// profiles, but a fiber harness never terminates on an electrical connector.
#[test]
fn fiber_harness_rejects_electrical_connector() {
    let mut specs = specifications("QsfpDd", "QSFP-DD", straight);
    specs["components"][2]["cable"]["medium"] = json!("fiber");
    rejects(
        specs,
        "fiber cable harness harness uses electrical connector QsfpDd",
    );
}
