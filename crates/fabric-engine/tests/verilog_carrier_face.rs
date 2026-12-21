#![cfg(feature = "verilog")]
//! RT-ARCH-741: a cable harness whose common face spans lane groups on several devices of one
//! carrier lowers as one assembly, because the face is the carrier's.
//!
//! The fixture is illustrative, not a vendor product claim: an eight-lane MPO16 trunk face on a
//! board (the carrier) is wired, four lanes each, to two four-port switches the board carries.
//! The carrier declares the face as a lane group and exports each lane to a device port, as any
//! wrapper exports a terminal. The harness fans the face out to two four-lane MPO8 leaf faces.
//! The expected legs are a hand-written oracle: trunk lane j is port `j % 4` of switch `j / 4`.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;

const LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.node4.v1" *)
module node4(inout wire [3:0] p, inout wire x); endmodule
(* blackbox, rt_spec = "fixture.trace.v1" *)
module trace(inout wire a, inout wire b); endmodule
(* rt_spec = "fixture.carrier8.v1" *)
module carrier8(inout wire [7:0] f0);
    wire x0, x1;
    node4 h0(.p(f0[3:0]), .x(x0));
    node4 h1(.p(f0[7:4]), .x(x1));
    trace link(.a(x0), .b(x1));
endmodule
(* blackbox, rt_spec = "fixture.spine16.v1" *)
module spine16(inout wire [7:0] f0); endmodule
(* blackbox, rt_spec = "fixture.leaf8.v1" *)
module leaf8(inout wire [3:0] f0); endmodule
(* blackbox, rt_spec = "fixture.mpo16_2xmpo8.v1" *)
module mpo16_2xmpo8(inout wire [7:0] a, inout wire [3:0] b, inout wire [3:0] c); endmodule
"#;

/// Two identical cells, each a trunk face (`trunk`), two leaf faces and the harness between.
fn design(trunk: &str) -> String {
    design_of(trunk, 2)
}

/// `cells` identical cells (one or two).
fn design_of(trunk: &str, cells: usize) -> String {
    let instances = ["cell c0();", "cell c1();"][..cells].join("\n    ");
    format!(
        r#"
(* rt_spec = "fixture.rack.v1" *)
module cell;
    wire [7:0] face;
    wire [3:0] l0f, l1f;
    {trunk}
    leaf8 leaf0(.f0(l0f));
    leaf8 leaf1(.f0(l1f));
    mpo16_2xmpo8 harness(.a(face), .b(l0f), .c(l1f));
endmodule
module design;
    {instances}
endmodule
"#
    )
}

const CARRIER: &str = "carrier8 carrier(.f0(face));";
const DIRECT: &str = "leaf8 d0(.f0(face[3:0])); leaf8 d1(.f0(face[7:4]));";

/// Four plain link ports, no lane group: the device the carrier wires its lanes to.
fn node4() -> Value {
    let ports = names("n", 4);
    let mut terminals: Vec<Value> = ports
        .iter()
        .enumerate()
        .map(|(i, t)| json!({"id": t, "logical_index": i, "modes": ["eth100"]}))
        .collect();
    terminals.push(json!({"id": "x", "logical_index": 4, "modes": ["eth100"]}));
    json!({
        "id": "fixture.node4.v1", "revision": "1", "kind": "switch", "switch_tier": "leaf",
        "source": source(),
        "interfaces": {"p": {"direction": "inout", "granularity": "link",
            "binding": {"kind": "fixed", "terminals": ports}, "required": false},
            "x": {"direction": "inout", "granularity": "link",
            "binding": {"kind": "fixed", "terminals": ["x"]}, "required": false}},
        "terminals": terminals,
        "modes": modes(),
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

/// The trace on the board between the two switches it carries.
fn trace() -> Value {
    let end = |id: &str| json!({"id": id, "modes": ["eth100"]});
    json!({
        "id": "fixture.trace.v1", "revision": "1", "kind": "internal_link", "source": source(),
        "interfaces": {
            "a": {"direction": "inout", "granularity": "link",
                  "binding": {"kind": "fixed", "terminals": ["a"]}, "required": true},
            "b": {"direction": "inout", "granularity": "link",
                  "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true}},
        "terminals": [end("a"), end("b")],
        "internal_link": {"protocol": "ethernet", "mode": "eth100",
                          "topology": "point_to_point", "bidirectional": true},
        "modes": modes(),
        "facts": {}
    })
}

/// A board with an eight-lane trunk face; lane i is exported to port `i % 4` of switch `i / 4`.
fn carrier8() -> Value {
    let lanes = names("t", 8);
    json!({
        "id": "fixture.carrier8.v1", "revision": "1", "kind": "board", "source": source(),
        "interfaces": {"f0": interface(&lanes, false)},
        "terminals": lanes.iter().enumerate().map(|(i, t)| json!({
            "id": t, "modes": ["eth100"], "connector": "Mpo16", "lane_group": "face0",
            "export": {"instance": [format!("h{}", i / 4)], "interface": "p", "bit": i % 4}}))
            .collect::<Vec<_>>(),
        "lane_groups": [{"id": "face0", "terminals": lanes}],
        "modes": modes(),
        "facts": {}
    })
}

/// A board with an eight-lane trunk face exported whole to the one eight-lane face of the switch it
/// carries: the leaf's own face mates cleanly, where the flat lowering mates the carrier's.
fn carrier1() -> Value {
    let lanes = names("t", 8);
    json!({
        "id": "fixture.carrier1.v1", "revision": "1", "kind": "board", "source": source(),
        "interfaces": {"f0": interface(&lanes, false)},
        "terminals": lanes.iter().enumerate().map(|(i, t)| json!({
            "id": t, "modes": ["eth100"], "connector": "Mpo16", "lane_group": "face0",
            "export": {"instance": ["s"], "interface": "f0", "bit": i}}))
            .collect::<Vec<_>>(),
        "lane_groups": [{"id": "face0", "terminals": lanes}],
        "modes": modes(),
        "facts": {}
    })
}

fn specifications() -> Value {
    json!({"format": "computwin.specifications.v1", "components": [
        json!({"id": "fixture.rack.v1", "revision": "1", "kind": "rack", "source": source(),
               "interfaces": {}, "terminals": [], "modes": [], "facts": {}}),
        node4(),
        trace(),
        carrier8(),
        switch("fixture.spine16.v1", "spine", "Mpo16", 8, "OSFP"),
        switch("fixture.leaf8.v1", "leaf", "Mpo8", 4, "QSFP-DD"),
        harness(straight),
    ]})
}

fn source() -> Value {
    json!({"title": "Illustrative carrier face fixture", "reference": "fixture", "revision": "1"})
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

fn project(body: &str) -> tempfile::TempDir {
    project_with(body, "", None)
}

/// The same project with one more module and one more component.
fn project_with(body: &str, library: &str, extra: Option<Value>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut specs = specifications();
    if let Some(extra) = extra {
        specs["components"].as_array_mut().unwrap().push(extra);
    }
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
        .expect("fixture specification must load");
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        format!("{LIBRARY}{library}{body}"),
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    dir
}

fn compile(body: &str) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&project(body).path().join("design.v"))
}

fn rejects(body: &str, expected: &str) {
    let error = match compile(body) {
        Ok(_) => panic!("native lowering accepted a harness that must reject: {expected}"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains(expected),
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

/// Trunk lane j is port `j % 4` of switch `j / 4`; the branch faces are as in the straight map.
fn oracle() -> BTreeSet<Leg> {
    let mut all = BTreeSet::new();
    for cell in ["c0", "c1"] {
        for j in 0..8u16 {
            let (face, k) = straight(j);
            let leaf = if face == "b" { "leaf0" } else { "leaf1" };
            all.insert((
                format!("{cell}/carrier/h{}/n{}", j / 4, j % 4),
                format!("{cell}/{leaf}/l{k}"),
                vec![format!("{cell}/harness")],
            ));
        }
    }
    all
}

#[test]
fn a_harness_face_on_a_carrier_spanning_two_devices_is_one_assembly() {
    let model = compile(&design(CARRIER)).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(legs(&model), oracle());
    let value = serde_json::to_value(&model.fabric).unwrap();
    let assemblies = value["cable_assemblies"].as_array().unwrap();
    assert_eq!(assemblies.len(), 2);
    for (cell, assembly) in ["c0", "c1"].iter().zip(assemblies) {
        let common = &assembly["terminals"][0]["termination"];
        // RT-ARCH-956: the connector sits on the carrier's face, not on lane 0's device port.
        assert_eq!(common["bind_port"], json!(format!("{cell}/carrier/t0")));
        let ports: Vec<String> = (0..8)
            .map(|j| format!("{cell}/carrier/h{}/n{}", j / 4, j % 4))
            .collect();
        assert_eq!(common["lane_ports"], json!(ports));
    }
    fabric_model::cable_assembly::validate_cable_assemblies(
        &model.fabric,
        &fabric_model::breakout::CheckedConnectorCatalog::select_builtin().unwrap(),
    )
    .unwrap();
}

/// The physical term archive round-trips cleanly and reproduces the exact assembly and leg wiring
/// across repeated carrier cells (RT-ARCH-741, 956).
fn term_archive_round_trips(body: &str) {
    term_archive_round_trips_in(&project(body));
}

fn term_archive_round_trips_in(dir: &tempfile::TempDir) {
    let entry = dir.path().join("design.v");
    let built =
        crate::phys::build(&entry).unwrap_or_else(|error| panic!("physical build: {error:#}"));
    assert_eq!(legs(&built), oracle_for(&built.fabric));
    built.assert_round_trip();
}

fn oracle_for(fabric: &fabric_model::FabricDef) -> BTreeSet<Leg> {
    if fabric
        .switches
        .iter()
        .any(|s| s.path.ends_with("/carrier/s"))
    {
        let mut all = BTreeSet::new();
        for cell in ["c0", "c1"] {
            for j in 0..8u16 {
                let (face, k) = straight(j);
                let leaf = if face == "b" { "leaf0" } else { "leaf1" };
                all.insert((
                    format!("{cell}/carrier/s/l{j}"),
                    format!("{cell}/{leaf}/l{k}"),
                    vec![format!("{cell}/harness")],
                ));
            }
        }
        all
    } else {
        oracle()
    }
}

/// The two-cell carrier design builds as terms and round-trips through `model.sqlite`: the harness
/// mates the face of the carrier that exports its lanes to two switches, where the leaf faces are
/// four lanes wide.
#[test]
fn the_two_cell_design_builds_as_terms_equal_to_the_flat_build() {
    term_archive_round_trips(&design(CARRIER));
}

/// A carrier that exports its face whole to one switch: the leaf's face fits the harness, and the
/// physical term build mates it cleanly.
#[test]
fn a_carrier_whose_leaf_face_mates_cleanly_builds_as_terms_equal_to_the_flat_build() {
    let library = r#"
(* rt_spec = "fixture.carrier1.v1" *)
module carrier1(inout wire [7:0] f0);
    spine16 s(.f0(f0));
endmodule
"#;
    // The library module comes after the blackboxes of LIBRARY, before the design.
    term_archive_round_trips_in(&project_with(
        &design("carrier1 carrier(.f0(face));"),
        library,
        Some(carrier1()),
    ));
}

/// The same face mated directly across two devices' four-lane faces, with no carrier face, is
/// still rejected: a device face is one whole face of its own width.
#[test]
fn a_harness_face_across_two_devices_without_a_carrier_is_rejected() {
    rejects(
        &design(DIRECT),
        "incompatible or missing connector at c0/d0/l0 for cable harness c0/harness",
    );
}

/// Control: the same harness on one device's eight-lane face lowers as before.
#[test]
fn control_one_device_face_still_lowers() {
    compile(&design("spine16 spine(.f0(face));")).unwrap_or_else(|error| panic!("{error:#}"));
}

/// The checked-in fixture is exactly this test's builder output, and compiles from disk.
#[test]
fn checked_in_fixture_matches_the_builders() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/carrier-face");
    if std::env::var_os("COMPUTWIN_WRITE_CARRIER_FIXTURE").is_some() {
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("devices.json"),
            serde_json::to_string_pretty(&specifications()).unwrap() + "\n",
        )
        .unwrap();
        fs::write(
            dir.join("design.v"),
            format!("{LIBRARY}{}", design_of(CARRIER, 1)),
        )
        .unwrap();
    }
    let on_disk: Value =
        serde_json::from_slice(&fs::read(dir.join("devices.json")).unwrap()).unwrap();
    assert_eq!(on_disk, specifications());
    assert_eq!(
        fs::read_to_string(dir.join("design.v")).unwrap(),
        format!("{LIBRARY}{}", design_of(CARRIER, 1))
    );
}
