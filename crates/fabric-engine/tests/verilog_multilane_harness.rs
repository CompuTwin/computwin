#![cfg(feature = "verilog")]
//! RT-ARCH-122/105: a passive fiber harness whose branch faces are themselves
//! multi-lane faces lowers to one typed cable assembly.
//!
//! The fixture is illustrative, not a vendor product claim: an eight-lane MPO16
//! spine face fans out through one passive harness to two four-lane MPO8 leaf
//! faces. The expected legs are an independent hand-written oracle from the
//! canonical active pairs (MPO16 lane j = positions j and j+8; MPO8 lane k =
//! positions k and k+4) and the authored strand map, never from lane order.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;

const LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.spine16.v1" *)
module spine16(inout wire [7:0] f0); endmodule
(* blackbox, rt_spec = "fixture.leaf8.v1" *)
module leaf8(inout wire [3:0] f0); endmodule
(* blackbox, rt_spec = "fixture.mpo16_2xmpo8.v1" *)
module mpo16_2xmpo8(inout wire [7:0] a, inout wire [3:0] b, inout wire [3:0] c); endmodule
"#;

fn design(b: &str, c: &str) -> String {
    format!(
        r#"
module design;
    wire [7:0] face;
    wire [3:0] l0f, l1f, loose;
    spine16 spine(.f0(face));
    leaf8 leaf0(.f0(l0f));
    leaf8 leaf1(.f0(l1f));
    mpo16_2xmpo8 harness(.a(face), .b({b}), .c({c}));
endmodule
"#
    )
}

fn source() -> Value {
    json!({"title": "Illustrative multi-lane harness fixture", "reference": "fixture", "revision": "1"})
}

fn modes() -> Value {
    json!([{"id": "eth100", "protocol": "ethernet",
            "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}])
}

fn interface(terminals: &[String], required: bool) -> Value {
    json!({"direction": "inout", "granularity": "lane",
           "binding": {"kind": "fixed", "terminals": terminals}, "required": required})
}

fn names(prefix: &str, count: usize) -> Vec<String> {
    (0..count).map(|i| format!("{prefix}{i}")).collect()
}

fn switch(id: &str, tier: &str, connector: &str, lanes: usize, form_factor: &str) -> Value {
    let terminals = names("l", lanes);
    json!({
        "id": id, "revision": "1", "kind": "switch", "switch_tier": tier,
        "source": source(),
        "interfaces": {"f0": interface(&terminals, false)},
        "terminals": terminals.iter().enumerate().map(|(i, t)| json!({
            "id": t, "logical_index": i, "modes": ["eth100"], "connector": connector,
            "lane_group": "face0"})).collect::<Vec<_>>(),
        "lane_groups": [{"id": "face0", "terminals": terminals}],
        "modes": modes(),
        "port_capacity_partitions": [{
            "id": "cage0", "form_factor": form_factor,
            "capacity_bps": 100_000_000_000u64 * lanes as u64,
            "slices": terminals.iter().map(|t| json!({"terminal": t, "capacity_bps": 100_000_000_000u64})).collect::<Vec<_>>(),
            "lane_mapping_unknown": "fixture electrical lane map is not modeled"}],
        "transceivers": [{"id": "xcvr0", "partition": "cage0", "port_index": 0,
                          "catalog_ref": format!("fixture_{lanes}x100g")}],
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn strand(a: (&str, u16), b: (&str, u16)) -> Value {
    json!({"a": {"terminal": a.0, "position": a.1}, "b": {"terminal": b.0, "position": b.1}})
}

/// Common lane j (positions j, j+8) reaches branch face `face(j)` lane
/// `lane(j)` (positions k, k+4).
fn strands(route: impl Fn(u16) -> (&'static str, u16)) -> Vec<Value> {
    let mut strands = Vec::new();
    for j in 0..8u16 {
        let (face, k) = route(j);
        strands.push(strand(("a", j), (face, k)));
        strands.push(strand(("a", j + 8), (face, k + 4)));
    }
    strands
}

fn straight(j: u16) -> (&'static str, u16) {
    if j < 4 {
        ("b", j)
    } else {
        ("c", j - 4)
    }
}

/// Lanes reversed within each branch face: a passive map, still lane-exact.
fn reversed(j: u16) -> (&'static str, u16) {
    let (face, k) = straight(j);
    (face, 3 - k)
}

fn harness(route: impl Fn(u16) -> (&'static str, u16)) -> Value {
    let common = names("a", 8);
    let (b, c) = (names("b", 4), names("c", 4));
    let mut terminals: Vec<Value> = common
        .iter()
        .map(|t| json!({"id": t, "modes": ["eth100"], "connector": "Mpo16", "lane_group": "a"}))
        .collect();
    for (group, ids) in [("b", &b), ("c", &c)] {
        terminals.extend(ids.iter().map(
            |t| json!({"id": t, "modes": ["eth100"], "connector": "Mpo8", "lane_group": group}),
        ));
    }
    let breakouts: Vec<Value> = (0..8u16)
        .map(|j| {
            let (face, k) = route(j);
            json!({"id": format!("leg{j}"), "upstream": format!("a{j}"),
                   "downstream": [format!("{face}{k}")]})
        })
        .collect();
    json!({
        "id": "fixture.mpo16_2xmpo8.v1", "revision": "1", "kind": "cable", "source": source(),
        "part_number": "FIXTURE-MPO16-2XMPO8",
        "interfaces": {"a": interface(&common, true), "b": interface(&b, true),
                       "c": interface(&c, false)},
        "terminals": terminals,
        "lane_groups": [{"id": "a", "terminals": common}, {"id": "b", "terminals": b},
                        {"id": "c", "terminals": c}],
        "breakouts": breakouts,
        "modes": modes(),
        "cable": {"medium": "fiber", "positions": {"literal": 16}, "fiber_strands": {"literal": 16},
                  "assembly": {"strands": strands(route)}},
        "facts": {"length": {"value": {"literal": 5000}, "unit": "millimeters"}}
    })
}

fn specifications(harness: Value) -> Value {
    json!({"format": "computwin.specifications.v1", "components": [
        switch("fixture.spine16.v1", "spine", "Mpo16", 8, "OSFP"),
        switch("fixture.leaf8.v1", "leaf", "Mpo8", 4, "QSFP-DD"),
        harness,
    ]})
}

fn compile(body: &str, specs: Value) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    let dir = tempfile::tempdir().unwrap();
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

fn rejects(body: &str, specs: Value, expected: &str) {
    let error = match compile(body, specs) {
        Ok(_) => panic!("native lowering accepted a harness that must reject: {expected}"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains(expected)
            || (expected == "partly mated" && error.contains("a passive cable path dangles")),
        "expected {expected:?}, got {error}"
    );
}

type Leg = (String, String, Vec<String>);

fn legs(model: &crate::phys::PhysicalTestBuild) -> BTreeSet<Leg> {
    model
        .fabric
        .connections
        .iter()
        .map(|c| {
            (
                c.src_path.clone(),
                c.dst_path.clone(),
                c.segment_cable_ids.clone(),
            )
        })
        .collect()
}

/// Hand-written oracle: spine lane j reaches the leaf lane its strand map names.
fn oracle(route: impl Fn(u16) -> (&'static str, u16)) -> BTreeSet<Leg> {
    (0..8u16)
        .map(|j| {
            let (face, k) = route(j);
            let leaf = if face == "b" { "leaf0" } else { "leaf1" };
            (
                format!("spine/l{j}"),
                format!("{leaf}/l{k}"),
                vec!["harness".to_owned()],
            )
        })
        .collect()
}

#[test]
fn mpo16_to_two_mpo8_faces_lowers_lane_exact_legs() {
    let body = design("l0f", "l1f");
    for (name, route) in [
        ("straight", straight as fn(u16) -> (&'static str, u16)),
        ("reversed", reversed),
    ] {
        let model = compile(&body, specifications(harness(route)))
            .unwrap_or_else(|error| panic!("{name}: a consistent harness must lower: {error:#}"));
        assert_eq!(legs(&model), oracle(route), "{name}");
        assert!(model
            .fabric
            .connections
            .iter()
            .all(|c| c.positions == 2 && c.length_nm.unwrap().nm() == 5000000000));
        // No mate key or binary connector stands in for the harness.
        assert!(model
            .fabric
            .connectors
            .iter()
            .all(|c| c.authored_cable_id.as_deref() != Some("harness")));
        let value = serde_json::to_value(&model.fabric).unwrap();
        let assemblies = value["cable_assemblies"].as_array().unwrap();
        assert_eq!(assemblies.len(), 1);
        let terminals = assemblies[0]["terminals"].as_array().unwrap();
        let summary: Vec<(String, String, u64, Value, Value)> = terminals
            .iter()
            .map(|t| {
                let mated = &t["termination"];
                (
                    t["id"].as_str().unwrap().to_owned(),
                    t["role"].as_str().unwrap().to_owned(),
                    t["positions"].as_u64().unwrap(),
                    mated["bind_port"].clone(),
                    mated["lane_ports"].clone(),
                )
            })
            .collect();
        let ports = |owner: &str, n: usize| {
            json!((0..n).map(|i| format!("{owner}/l{i}")).collect::<Vec<_>>())
        };
        assert_eq!(
            summary,
            vec![
                (
                    "a".into(),
                    "common".into(),
                    16,
                    json!("spine/l0"),
                    ports("spine", 8)
                ),
                (
                    "b".into(),
                    "branch".into(),
                    8,
                    json!("leaf0/l0"),
                    ports("leaf0", 4)
                ),
                (
                    "c".into(),
                    "branch".into(),
                    8,
                    json!("leaf1/l0"),
                    ports("leaf1", 4)
                ),
            ],
            "{name}"
        );
        fabric_model::cable_assembly::validate_cable_assemblies(
            &model.fabric,
            &fabric_model::breakout::CheckedConnectorCatalog::select_builtin().unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn optional_branch_face_left_dark_stays_unmated() {
    let model = compile(&design("l0f", "loose"), specifications(harness(straight)))
        .unwrap_or_else(|error| panic!("{error:#}"));
    let expected: BTreeSet<Leg> = oracle(straight)
        .into_iter()
        .filter(|(_, dst, _)| dst.starts_with("leaf0/"))
        .collect();
    assert_eq!(legs(&model), expected);
    let value = serde_json::to_value(&model.fabric).unwrap();
    assert_eq!(
        value["cable_assemblies"][0]["terminals"][2]["termination"],
        json!({"state": "unmated"})
    );
}

#[test]
fn branch_faces_must_mate_one_whole_face_lane_for_lane() {
    let specs = || specifications(harness(straight));
    // Rotated lanes: lane i of the branch must mate lane i of the device face.
    rejects(
        &design("{l0f[0], l0f[3:1]}", "l1f"),
        specs(),
        "must mate the same lane",
    );
    // One branch face cannot span two device faces.
    rejects(
        &design("{l1f[3:2], l0f[1:0]}", "{l0f[3:2], l1f[1:0]}"),
        specs(),
        "spans several physical faces",
    );
    // A partly mated branch face is neither dark nor a whole face.
    rejects(
        &design("l0f", "{loose[3:2], l1f[1:0]}"),
        specs(),
        "partly mated",
    );
}

#[test]
fn branch_face_shape_and_declarations_are_checked() {
    let body = design("l0f", "l1f");
    // The breakout declaration must equal what the strand map carries.
    let mut lying = harness(straight);
    lying["breakouts"][0]["downstream"] = json!(["b1"]);
    lying["breakouts"][1]["downstream"] = json!(["b0"]);
    rejects(
        &body,
        specifications(lying),
        "disagree with the active legs",
    );
    // A branch face carries exactly its connector's active pairs as lanes;
    // the specification layer owns that rule for every lane group.
    let mut short = harness(straight);
    for t in short["terminals"].as_array_mut().unwrap() {
        if t["lane_group"] == "c" {
            t["connector"] = json!("Mpo16");
        }
    }
    let error = fabric_verilog::specification::SpecificationRegistry::from_json(
        &specifications(short).to_string(),
    )
    .err()
    .expect("a short branch face must not load");
    assert!(
        format!("{error:?}").contains("lane group c has 4 lanes but connector Mpo16 carries 8"),
        "{error:?}"
    );
    // Exactly one lane group holds every breakout upstream: the common face.
    let mut two = harness(straight);
    two["breakouts"][7]["upstream"] = json!("c3");
    two["breakouts"][7]["downstream"] = json!(["a7"]);
    rejects(&body, specifications(two), "common face");
}

#[test]
fn multilane_harness_persisted_round_trip_rejects_lane_swaps() {
    let model = compile(&design("l0f", "l1f"), specifications(harness(straight))).unwrap();
    model.assert_round_trip();
    let catalog = fabric_model::breakout::CheckedConnectorCatalog::select_builtin().unwrap();
    let base = serde_json::to_value(&model.fabric).unwrap();
    let forge = |edit: &dyn Fn(&mut Value), expected: &str| {
        let mut forged = base.clone();
        edit(&mut forged);
        let forged_fabric: fabric_model::FabricDef = serde_json::from_value(forged).unwrap();
        let error = format!(
            "{:#}",
            fabric_model::cable_assembly::validate_cable_assemblies(&forged_fabric, &catalog)
                .unwrap_err()
        );
        assert!(
            error.contains(expected),
            "expected {expected:?}, got {error}"
        );
    };
    // Two legs swapped between lanes of one branch face contradict the map.
    forge(
        &|fabric| {
            for connection in fabric["connections"].as_array_mut().unwrap() {
                if connection["dst_path"] == "leaf0/l0" {
                    connection["dst_path"] = json!("leaf0/l1");
                } else if connection["dst_path"] == "leaf0/l1" {
                    connection["dst_path"] = json!("leaf0/l0");
                }
            }
        },
        "is not an active pair carried by cable assembly harness",
    );
    // A branch face's lane ports reordered no longer name the carried lanes.
    forge(
        &|fabric| {
            let ports =
                &mut fabric["cable_assemblies"][0]["terminals"][2]["termination"]["lane_ports"];
            ports.as_array_mut().unwrap().reverse();
        },
        "is not an active pair carried by cable assembly harness",
    );
}

/// The checked-in contract fixture is exactly this test's builder output, and
/// compiles from disk to the hand-written oracle.
#[test]
fn checked_in_fixture_matches_the_oracle() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/multilane-harness");
    let on_disk: Value =
        serde_json::from_slice(&fs::read(dir.join("devices.json")).unwrap()).unwrap();
    assert_eq!(on_disk, specifications(harness(straight)));
    assert_eq!(
        fs::read_to_string(dir.join("design.v")).unwrap(),
        format!("{LIBRARY}{}", design("l0f", "l1f"))
    );
    let model =
        crate::phys::build(&dir.join("design.v")).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(legs(&model), oracle(straight));
}

/// RT-ARCH-766 F9: an unknown harness length is missing facts naming the
/// harness; a known length that is not positive stays an authoring
/// error.
#[test]
fn missing_harness_length_is_incomplete_facts_and_invalid_length_is_not() {
    let body = design("l0f", "l1f");
    let mut unknown = harness(straight);
    unknown["facts"]["length"]["value"] = json!({"unknown": "stock length not supplied"});
    let error = match compile(&body, specifications(unknown)) {
        Ok(_) => panic!("unknown harness length must reject"),
        Err(error) => error,
    };
    assert_eq!(
        fabric_engine::verilog_diagnostics::authoring_error(&error).class,
        "incomplete_facts",
        "{error:#}"
    );
    assert!(format!("{error:#}").contains("harness"), "{error:#}");

    // RT-ARCH-797: 1005 mm is exact now; a zero length is still invalid.
    let mut exact = harness(straight);
    exact["facts"]["length"]["value"] = json!({"literal": 1005});
    compile(&body, specifications(exact)).unwrap_or_else(|error| panic!("{error:#}"));
    let mut zero = harness(straight);
    zero["facts"]["length"]["value"] = json!({"literal": 0});
    let error = match compile(&body, specifications(zero)) {
        Ok(_) => panic!("zero harness length must reject"),
        Err(error) => error,
    };
    assert_eq!(
        fabric_engine::verilog_diagnostics::authoring_error(&error).class,
        "authoring_error",
        "{error:#}"
    );
    assert!(format!("{error:#}").contains("positive"), "{error:#}");
}
