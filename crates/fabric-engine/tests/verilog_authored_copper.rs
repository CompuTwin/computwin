#![cfg(feature = "verilog")]
//! RT-ARCH-740: a design authors its own electrical connectors and uses them on copper.
//!
//! One construct, no second spelling: a `connectors` entry of a specification file is the
//! connector. Lane `j` of an authored cage is `active_pairs[j]`; a ground is a contact whose
//! function is `ground` and that no active pair uses. Cages, panels, copper cables and
//! harness breakouts all name the entry the way they name a built-in one. The fixtures are
//! illustrative parts, not vendor facts.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;

const LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.host2.v1" *)
module host2(inout wire [1:0] f0); endmodule
(* blackbox, rt_spec = "fixture.host1.v1" *)
module host1(inout wire [0:0] f0); endmodule
(* blackbox, rt_spec = "fixture.cable_2_2.v1" *)
module cable_2_2(inout wire [1:0] a, inout wire [1:0] b); endmodule
(* blackbox, rt_spec = "fixture.cable_2_1x2.v1" *)
module cable_2_1x2(inout wire [1:0] a, inout wire [0:0] b, inout wire [0:0] c); endmodule
"#;

const TWO_ENDED: &str = r#"
module design;
    wire [1:0] fa, fb;
    host2 left(.f0(fa));
    host2 right(.f0(fb));
    cable_2_2 dac(.a(fa), .b(fb));
endmodule
"#;

const BREAKOUT: &str = r#"
module design;
    wire [1:0] face;
    wire [0:0] l0f, l1f;
    host2 spine(.f0(face));
    host1 leaf0(.f0(l0f));
    host1 leaf1(.f0(l1f));
    cable_2_1x2 harness(.a(face), .b(l0f), .c(l1f));
endmodule
"#;

fn source() -> Value {
    json!({"title": "Illustrative authored copper fixture", "reference": "fixture", "revision": "1"})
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

fn contact(position: u8, function: &str) -> Value {
    json!({"position": position, "function": function})
}

/// The authored cages: lane j is pair j, the last contact is the ground.
fn catalog_entries() -> Value {
    json!([
        {"id": "Hdr2", "kind": "electrical", "positions": 6,
         "active_pairs": [{"tx_position": 0, "rx_position": 2},
                          {"tx_position": 1, "rx_position": 3}],
         "contacts": [contact(0, "tx0"), contact(1, "tx1"), contact(2, "rx0"),
                      contact(3, "rx1"), contact(4, "ground"), contact(5, "ground")]},
        {"id": "Hdr1", "kind": "electrical", "positions": 3,
         "active_pairs": [{"tx_position": 0, "rx_position": 1}],
         "contacts": [contact(0, "tx0"), contact(1, "rx0"), contact(2, "ground")]}
    ])
}

/// A device whose one face is a bare cage of `connector` with `lanes` lanes.
fn host(id: &str, connector: &str, lanes: usize) -> Value {
    let terminals = names("l", lanes);
    json!({
        "id": id, "revision": "1", "kind": "switch", "switch_tier": "leaf",
        "source": source(),
        "interfaces": {"f0": interface(&terminals, false)},
        "terminals": terminals.iter().enumerate().map(|(i, t)| json!({
            "id": t, "logical_index": i, "modes": ["eth50"], "connector": connector,
            "lane_group": "face0"})).collect::<Vec<_>>(),
        "lane_groups": [{"id": "face0", "terminals": terminals}],
        "modes": modes(),
        "port_capacity_partitions": [{
            "id": "cage0", "form_factor": connector,
            "capacity_bps": 50_000_000_000u64 * lanes as u64,
            "slices": terminals.iter().map(|t| json!({"terminal": t, "capacity_bps": 50_000_000_000u64})).collect::<Vec<_>>(),
            "lane_mapping_unknown": "fixture electrical lane map is not modeled"}],
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn strand(a: (&str, u16), b: (&str, u16)) -> Value {
    json!({"a": {"terminal": a.0, "position": a.1}, "b": {"terminal": b.0, "position": b.1}})
}

/// A cable of `medium`. `ends` are (group, connector, lanes); breakout j joins lane j of the
/// first end to lane k of the face named by `legs[j]`. Catalog convention: the first position
/// of a pair is Tx, the second Rx, and a cable wires near Tx to far Rx.
fn cable(
    id: &str,
    medium: &str,
    ends: &[(&str, &str, usize)],
    legs: &[(&str, usize)],
    strands: Vec<Value>,
) -> Value {
    let mut terminals = Vec::new();
    let mut groups = Vec::new();
    let mut ifaces = serde_json::Map::new();
    for (group, conn, lanes) in ends {
        let ids = names(group, *lanes);
        terminals.extend(
            ids.iter().map(
                |t| json!({"id": t, "modes": ["eth50"], "connector": conn, "lane_group": group}),
            ),
        );
        groups.push(json!({"id": group, "terminals": ids}));
        ifaces.insert((*group).into(), interface(&ids, true));
    }
    let breakouts: Vec<Value> = legs
        .iter()
        .enumerate()
        .map(|(j, (face, k))| {
            json!({"id": format!("leg{j}"), "upstream": format!("{}{j}", ends[0].0),
                   "downstream": [format!("{face}{k}")]})
        })
        .collect();
    json!({
        "id": id, "revision": "1", "kind": "cable", "source": source(),
        "part_number": "FIXTURE-AUTHORED-DAC",
        "interfaces": Value::Object(ifaces),
        "terminals": terminals, "lane_groups": groups, "breakouts": breakouts,
        "modes": modes(),
        "cable": {"medium": medium, "positions": {"literal": 6},
                  "assembly": {"strands": strands}},
        "facts": {"length": {"value": {"literal": 2000}, "unit": "millimeters"}}
    })
}

fn two_ended_cable() -> Value {
    cable(
        "fixture.cable_2_2.v1",
        "copper",
        &[("a", "Hdr2", 2), ("b", "Hdr2", 2)],
        &[("b", 0), ("b", 1)],
        vec![
            strand(("a", 0), ("b", 2)),
            strand(("a", 2), ("b", 0)),
            strand(("a", 1), ("b", 3)),
            strand(("a", 3), ("b", 1)),
            strand(("a", 4), ("b", 4)),
            strand(("a", 5), ("b", 5)),
        ],
    )
}

fn breakout_cable() -> Value {
    cable(
        "fixture.cable_2_1x2.v1",
        "copper",
        &[("a", "Hdr2", 2), ("b", "Hdr1", 1), ("c", "Hdr1", 1)],
        &[("b", 0), ("c", 0)],
        vec![
            strand(("a", 0), ("b", 1)),
            strand(("a", 2), ("b", 0)),
            strand(("a", 1), ("c", 1)),
            strand(("a", 3), ("c", 0)),
            strand(("a", 4), ("b", 2)),
            strand(("a", 5), ("c", 2)),
        ],
    )
}

fn file(components: Vec<Value>) -> Value {
    json!({"format": "computwin.specifications.v1", "components": components,
           "connectors": catalog_entries()})
}

fn two_ended_specs() -> Value {
    file(vec![host("fixture.host2.v1", "Hdr2", 2), two_ended_cable()])
}

fn breakout_specs() -> Value {
    file(vec![
        host("fixture.host2.v1", "Hdr2", 2),
        host("fixture.host1.v1", "Hdr1", 1),
        breakout_cable(),
    ])
}

#[derive(Debug)]
struct CopperModel {
    archive: Option<tempfile::TempDir>,
    fabric: fabric_model::FabricDef,
    stored: fabric_engine::model_store::StoredModel,
}

fn build_copper_entry(entry: &std::path::Path) -> anyhow::Result<CopperModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir()?;
    physical::build_archive_with(
        entry,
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
    let fabric = stored.fabric()?;
    Ok(CopperModel {
        archive: Some(archive),
        fabric,
        stored,
    })
}

fn compile(body: &str, specs: Value) -> anyhow::Result<CopperModel> {
    let dir = project(body, specs);
    build_copper_entry(&dir.path().join("design.v"))
}

fn project(body: &str, specs: Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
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
    dir
}

fn rejects(body: &str, specs: Value, expected: &str) {
    let error = match compile(body, specs) {
        Ok(_) => panic!("accepted a design that must reject: {expected}"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error}"
    );
}

fn legs(model: &CopperModel) -> BTreeSet<(String, String)> {
    model
        .fabric
        .connections
        .iter()
        .map(|c| (c.src_path.clone(), c.dst_path.clone()))
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// Case 2 (RT-ARCH-1004): a two-ended multi-lane copper cable between bare cages, sourced or
/// authored, is one cable with two whole lane faces; each lane is its own link (lane `l` is the
/// catalog's active pair `l`). The harness is not the way to author it.
#[test]
fn a_two_ended_multilane_copper_cable_between_authored_cages_is_one_link_per_lane() {
    let mut specs = two_ended_specs();
    let cable = specs["components"][1].as_object_mut().unwrap();
    cable.remove("breakouts");
    cable["cable"].as_object_mut().unwrap().remove("assembly");
    let model = compile(TWO_ENDED, specs).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(
        legs(&model),
        pairs(&[("left/l0", "right/l0"), ("left/l1", "right/l1")])
    );
}

/// Case 3: a copper harness breakout whose common end and legs are authored connectors.
#[test]
fn a_copper_harness_breakout_lowers_through_authored_connectors() {
    let model = compile(BREAKOUT, breakout_specs()).unwrap();
    assert_eq!(
        legs(&model),
        pairs(&[("spine/l0", "leaf0/l0"), ("spine/l1", "leaf1/l0")])
    );
    let assembly = &model.fabric.cable_assemblies[0];
    assert_eq!(assembly.medium, fabric_model::CableMedium::Copper);
    let connectors: BTreeSet<_> = assembly
        .terminals
        .iter()
        .filter_map(|t| t.connector_type.clone())
        .collect();
    assert_eq!(
        connectors,
        BTreeSet::from(["Hdr1".to_string(), "Hdr2".to_string()])
    );
}

/// Case 4: a contact that carries a signal cannot also be the ground.
#[test]
fn an_active_pair_position_that_is_a_ground_is_rejected_naming_the_entry() {
    let mut specs = two_ended_specs();
    specs["connectors"][0]["contacts"][2] = contact(2, "ground");
    rejects(
        TWO_ENDED,
        specs,
        "connector `Hdr2`: contact 2 is a ground but active pair 0 uses it",
    );
}

/// The ground function is spelled `ground`; a near miss is rejected by name.
#[test]
fn a_near_miss_ground_spelling_is_rejected_by_name() {
    let mut specs = two_ended_specs();
    specs["connectors"][0]["contacts"][4] = contact(4, "gnd");
    rejects(
        TWO_ENDED,
        specs,
        "connector `Hdr2`: contact 4 is written `gnd`; the ground function is spelled `ground`",
    );
}

/// A ground contact mates a ground contact.
#[test]
fn a_ground_contact_must_mate_a_ground_contact() {
    let mut specs = two_ended_specs();
    let mut mate = specs["connectors"][0].clone();
    mate["id"] = json!("Hdr2s");
    mate["contacts"][4] = contact(4, "shield");
    specs["connectors"][0]["mates_with"] = json!(["Hdr2s"]);
    specs["connectors"].as_array_mut().unwrap().push(mate);
    rejects(
        TWO_ENDED,
        specs,
        "connector `Hdr2`: ground contact 4 of Hdr2 mates Hdr2s contact 4, which is shield, not ground",
    );
}

/// Case 5: a fiber cable on an authored electrical connector is still rejected.
#[test]
fn a_fiber_cable_on_an_authored_electrical_connector_is_rejected() {
    let mut specs = breakout_specs();
    specs["components"][2]["cable"]["medium"] = json!("fiber");
    rejects(
        BREAKOUT,
        specs,
        "fiber cable harness harness uses electrical connector Hdr2",
    );
}

/// RT-ARCH-955: a copper harness on a connector the design authored as OPTICAL is refused with
/// the citation gap, by the flat compile and by the entry `computwin build` takes (the term track
/// first, the flat track on its typed refusal), in the same words: the engine's lowering and the
/// model's reload path ask one catalog capability.
#[test]
fn a_copper_harness_on_an_authored_optical_connector_is_refused_by_every_entry_in_one_wording() {
    let mut specs = breakout_specs();
    specs["connectors"][0]["kind"] = json!("optical");
    specs["connectors"][0]["contacts"] = json!([]);
    let expected = "electrical connector Hdr2 has no sourced contact catalog entry (citation gap)";
    rejects(BREAKOUT, specs.clone(), expected);
    let dir = project(BREAKOUT, specs);
    let fail_archive = tempfile::tempdir().unwrap();
    let error = fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        fail_archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("the build entry refuses copper on an optical connector");
    assert!(format!("{error:#}").contains(expected), "{error:#}");
}

/// Case 1: a passive copper shuffle panel of authored connectors keeps its lane mapping.
#[test]
fn a_copper_shuffle_panel_of_authored_connectors_keeps_its_mapping() {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panels");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        for terminal in component
            .get_mut("terminals")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            terminal["connector"] = json!("Hdr1");
        }
        if component["kind"] == "cable" {
            component["cable"]["medium"] = json!("copper");
            component["cable"]["positions"] = json!({"literal": 3});
            component["cable"]
                .as_object_mut()
                .unwrap()
                .remove("fiber_strands");
        }
        if component["id"] == "fixture.panel.v1" {
            component["panel"]["wiring"] = json!({"type": "shuffle", "mapping": [1, 2, 0]});
        }
    }
    specs["connectors"] = json!([catalog_entries()[1].clone()]);
    fs::write(&path, specs.to_string()).unwrap();
    let model = build_copper_entry(&dir.path().join("design.v")).unwrap();
    assert_eq!(model.fabric.connections.len(), 3);
    assert!(model
        .fabric
        .connections
        .iter()
        .all(|c| c.medium == fabric_model::CableMedium::Copper));
    for (from, to) in [(0, 1), (1, 2), (2, 0)] {
        let left = format!("rack/pairs[{from}]/left/nic0");
        let right = format!("rack/pairs[{to}]/right/nic0");
        assert!(
            model
                .fabric
                .connections
                .iter()
                .any(|c| (c.src_path == left && c.dst_path == right)
                    || (c.src_path == right && c.dst_path == left)),
            "{left} should reach {right}"
        );
    }
}

/// The checked-in breakout exercises the same connector facts as the cases above and builds
/// through the term track. Its three reachability and partition rows match independent flat lowering.
#[test]
fn the_breakout_fixture_matches_the_cases_and_names_its_build_track() {
    use fabric_validate::domains::DomainDescriptors;
    use fabric_validate::graph::{
        summarize_fabric_only_reachability, summarize_full_mesh_reachability,
        summarize_no_partitions, word_no_partitions, word_reachability,
    };

    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/authored-copper");
    let stored: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    assert_eq!(stored, breakout_specs());

    let path = fixture.join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &path,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let flat = reopened.fabric().unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(&flat).unwrap();
    let (graph, _scratch) =
        fabric_verify::generators::build_graph_from_def_with_scope(&flat, scope).unwrap();
    let domains = DomainDescriptors::from_fabric(&flat);
    for (id, expected) in [
        (
            "graph.full_mesh_reachability",
            word_reachability(&summarize_full_mesh_reachability(&graph, &domains)),
        ),
        (
            "graph.fabric_only_reachability",
            word_reachability(&summarize_fabric_only_reachability(&graph, &domains)),
        ),
        (
            "graph.no_partitions",
            word_no_partitions(&summarize_no_partitions(&graph, &domains)),
        ),
    ] {
        let actual = built
            .checks
            .report
            .checks()
            .iter()
            .find(|r| r.check_name() == id)
            .unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(actual.passed, expected.passed, "{id}");
        assert_eq!(actual.message, expected.message, "{id}");
        assert_eq!(actual.details, expected.details, "{id}");
    }
}

#[test]
fn nicless_reports_preserve_disconnected_and_unassessed_subjects() {
    use fabric_analysis::check_summary::ReachabilityOutcome;
    use fabric_engine::build::{design_rows::design_rows, term_lower, BuildCx};
    use fabric_validate::domains::DomainDescriptors;
    use fabric_validate::graph::{
        summarize_fabric_only_reachability, summarize_full_mesh_reachability,
        summarize_no_partitions,
    };

    // Each placement has the same term, with three switches and a breakout. Different placements
    // are disconnected, and some labels have double-digit indices.
    let islands = project(
        &format!("{} module design; genvar i; generate for (i=0; i<12; i=i+1) begin: islands section island(); end endgenerate endmodule",
            BREAKOUT.replace("module design;", "module section;")),
        breakout_specs(),
    );
    let mut specs = breakout_specs();
    specs["components"].as_array_mut().unwrap().push(json!({
        "id": "fixture.nicless.compute", "revision": "1", "kind": "computer",
        "source": source(), "interfaces": {}, "terminals": [], "modes": [],
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
    }));
    let unassessed = project(
        &format!(
            "(* blackbox, rt_spec=\"fixture.nicless.compute\" *) module monitor; endmodule
{}",
            BREAKOUT.replace("wire [1:0] face;", "monitor observer(); wire [1:0] face;")
        ),
        specs,
    );
    let split_chips = tempfile::tempdir().unwrap();
    let composite = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/composite-switch");
    for file in ["design.json", "devices.json"] {
        fs::copy(composite.join(file), split_chips.path().join(file)).unwrap();
    }
    let design_source = fs::read_to_string(composite.join("design.v")).unwrap();
    let declaration = design_source.split("module design;").next().unwrap();
    assert!(declaration.contains("    chip_link link("));
    let declaration = declaration
        .lines()
        .filter(|line| !line.contains("    chip_link link("))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(split_chips.path().join("design.v"), format!(
        "{declaration}\nmodule design; wire [1:0] a,b; tray left(.port(a)); tray right(.port(b)); endmodule"
    )).unwrap();

    let mut panel = lane_panel(&[0, 1]);
    panel["interfaces"]["front"]["required"] = json!(false);
    panel["interfaces"]["back"]["required"] = json!(false);
    let no_subject = project(
        r#"(* blackbox, rt_spec="fixture.panel2.v1" *)
        module panel(inout wire [1:0] front, back); endmodule
        (* rt_spec="fixture.nicless.rack" *)
        module rack; wire [1:0] f,b; panel p(.front(f), .back(b)); endmodule
        module design; rack r(); endmodule"#,
        file(vec![
            panel,
            json!({
                "id": "fixture.nicless.rack", "revision": "1", "source": source(), "kind": "rack",
                "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
            }),
        ]),
    );

    for (fixture, description) in [
        (islands, "disconnected"),
        (split_chips, "split switch ports"),
        (unassessed, "unassessed"),
        (no_subject, "absent"),
    ] {
        let path = fixture.path().join("design.v");
        let flat = build_copper_entry(&path).unwrap().fabric;
        let scope = fabric_engine::native_reachability_scope_contract(&flat).unwrap();
        let (graph, _scratch) =
            fabric_verify::generators::build_graph_from_def_with_scope(&flat, scope).unwrap();
        let domains = DomainDescriptors::from_fabric(&flat);
        let expected = summarize_full_mesh_reachability(&graph, &domains);
        let expected_outcome = match description {
            "disconnected" => ReachabilityOutcome::NiclessDisconnected {
                groups: 12,
                switch_devices: 36,
                sample_groups: (0..10)
                    .map(|index| {
                        ["leaf0", "leaf1", "spine"]
                            .into_iter()
                            .map(|part| format!("islands[{index}]/island/{part}"))
                            .collect()
                    })
                    .collect(),
            },
            "split switch ports" => ReachabilityOutcome::NiclessDisconnected {
                groups: 2,
                switch_devices: 2,
                sample_groups: vec![vec!["left".into()], vec!["right".into()]],
            },
            "unassessed" => ReachabilityOutcome::NiclessComputeUnassessed {
                compute_devices: 1,
                switch_devices: 3,
            },
            "absent" => ReachabilityOutcome::NoSubject,
            _ => unreachable!(),
        };
        assert_eq!(expected.outcome, expected_outcome, "{description}");

        let project = fabric_verilog::project::Project::load(&path).unwrap();
        let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
        let blocks = fabric_verilog::elaborate::Elaborator::default()
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let cx = BuildCx::new(&blocks, &registry).unwrap();
        let model = term_lower(&cx).unwrap();
        let rows = design_rows(&cx, &model).unwrap();
        assert_eq!(rows.full_mesh.unwrap(), expected, "{description}");
        assert_eq!(
            rows.fabric_only.unwrap(),
            summarize_fabric_only_reachability(&graph, &domains),
            "{description}"
        );
        assert_eq!(
            rows.partitions.unwrap(),
            summarize_no_partitions(&graph, &domains),
            "{description}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// RT-ARCH-968: a harness leg across a copper panel on a connector with a ground.
//
// The smallest trunk of the XIAO cluster: a leaf's 6-pin header, a harness with two legs on a
// 3-position connector (tx, rx, ground; the assembly's strands map every position), a copper
// shuffle panel on that connector, a two-ended lead, a spine port.

/// How the trunk's legs reach the spine ports.
#[derive(Clone, Copy, PartialEq)]
enum Reach {
    /// Leg, panel front face, panel back face, lead, spine port.
    ThroughPanel,
    /// Leg straight on a spine port.
    Direct,
}

/// `ground`: the connectors have a ground (3 and 6 positions) or only their active pairs (2 and
/// 4). `lead_without_ground`: the lead and everything behind the panel's back faces is the
/// 2-position connector `Jst2` whatever `ground` says.
fn trunk_specs(ground: bool, lead_without_ground: bool) -> Value {
    let source = json!({"reference": "mini", "revision": "1", "title": "minimal XIAO trunk"});
    let modes = json!([{"id": "uart", "lanes": {"literal": 1}, "protocol": "electrical",
                        "rate_bps": {"literal": 5_000_000}}]);
    let iface = |terminals: &[&str], granularity: &str, required: bool| {
        json!({"binding": {"kind": "fixed", "terminals": terminals}, "direction": "inout",
               "granularity": granularity, "required": required})
    };
    let term = |id: &str, connector: &str, group: Option<&str>, index: Option<u32>| {
        let mut t = json!({"id": id, "connector": connector, "modes": ["uart"]});
        if let Some(group) = group {
            t["lane_group"] = json!(group);
        }
        if let Some(index) = index {
            t["logical_index"] = json!(index);
        }
        t
    };
    let jst_positions = if ground { 3 } else { 2 };
    let mut jst_contacts = vec![contact(0, "tx"), contact(1, "rx")];
    let mut hdr_contacts = vec![
        contact(0, "tx0"),
        contact(1, "tx1"),
        contact(2, "rx0"),
        contact(3, "rx1"),
    ];
    if ground {
        jst_contacts.push(contact(2, "ground"));
        hdr_contacts.push(contact(4, "ground"));
        hdr_contacts.push(contact(5, "ground"));
    }
    let hdr_positions = hdr_contacts.len();
    let connectors = json!([
        {"id": "Jst3", "kind": "electrical", "positions": jst_positions, "mates_with": ["Jst3"],
         "active_pairs": [{"tx_position": 0, "rx_position": 1}], "contacts": jst_contacts},
        {"id": "Jst2", "kind": "electrical", "positions": 2, "mates_with": ["Jst2"],
         "active_pairs": [{"tx_position": 0, "rx_position": 1}],
         "contacts": [contact(0, "tx"), contact(1, "rx")]},
        {"id": "Hdr6", "kind": "electrical", "positions": hdr_positions, "mates_with": ["Hdr6"],
         "active_pairs": [{"tx_position": 0, "rx_position": 2}, {"tx_position": 1, "rx_position": 3}],
         "contacts": hdr_contacts},
    ]);
    let behind = if lead_without_ground { "Jst2" } else { "Jst3" };
    let slice = |t: &str| json!({"terminal": t, "capacity_bps": 5_000_000});
    let partition = |id: &str, form: &str, terminals: &[&str]| {
        json!({"id": id, "form_factor": form, "capacity_bps": 5_000_000 * terminals.len() as u64,
               "lane_mapping_unknown": "not modeled",
               "slices": terminals.iter().map(|t| slice(t)).collect::<Vec<_>>()})
    };
    let rack_units = json!({"rack_units": {"unit": "rack_units", "value": {"literal": 1}}});
    let switch = json!({
        "id": "mini.cmod.v1", "revision": "1", "source": source, "modes": modes,
        "kind": "switch", "switch_tier": "leaf", "facts": rack_units,
        "interfaces": {"down": iface(&["p0", "p1"], "lane", false), "up": iface(&["p2", "p3"], "lane", false)},
        "lane_groups": [{"id": "g0", "terminals": ["p0"]}, {"id": "g1", "terminals": ["p1"]},
                        {"id": "hdr", "terminals": ["p2", "p3"]}],
        "port_capacity_partitions": [partition("g0", behind, &["p0"]), partition("g1", behind, &["p1"]),
                                     partition("hdr", "Hdr6", &["p2", "p3"])],
        "terminals": [term("p0", behind, Some("g0"), Some(0)), term("p1", behind, Some("g1"), Some(1)),
                      term("p2", "Hdr6", Some("hdr"), Some(2)), term("p3", "Hdr6", Some("hdr"), Some(3))],
    });
    let mut strands = vec![
        strand(("a", 0), ("b", 0)),
        strand(("a", 2), ("b", 1)),
        strand(("a", 1), ("c", 0)),
        strand(("a", 3), ("c", 1)),
    ];
    if ground {
        strands.push(strand(("a", 4), ("b", 2)));
        strands.push(strand(("a", 5), ("c", 2)));
    }
    let trunk = json!({
        "id": "mini.trunk.v1", "revision": "1", "source": source, "modes": modes, "kind": "cable",
        "part_number": "MINI-TRUNK",
        "facts": {"length": {"unit": "millimeters", "value": {"literal": 500}}},
        "cable": {"medium": "copper", "positions": {"literal": hdr_positions},
                  "assembly": {"strands": strands}},
        "breakouts": [{"id": "leg0", "upstream": "a0", "downstream": ["b0"]},
                      {"id": "leg1", "upstream": "a1", "downstream": ["c0"]}],
        "interfaces": {"a": iface(&["a0", "a1"], "lane", true), "b": iface(&["b0"], "lane", true),
                       "c": iface(&["c0"], "lane", true)},
        "lane_groups": [{"id": "a", "terminals": ["a0", "a1"]}, {"id": "b", "terminals": ["b0"]},
                        {"id": "c", "terminals": ["c0"]}],
        "terminals": [term("a0", "Hdr6", Some("a"), None), term("a1", "Hdr6", Some("a"), None),
                      term("b0", "Jst3", Some("b"), None), term("c0", "Jst3", Some("c"), None)],
    });
    let front: Vec<String> = (0..4).map(|i| format!("f{i}")).collect();
    let back: Vec<String> = (0..4).map(|i| format!("b{i}")).collect();
    let front_refs: Vec<&str> = front.iter().map(String::as_str).collect();
    let back_refs: Vec<&str> = back.iter().map(String::as_str).collect();
    let panel_terminals: Vec<Value> = front
        .iter()
        .map(|t| term(t, "Jst3", Some(t), None))
        .chain(back.iter().map(|t| term(t, behind, Some(t), None)))
        .collect();
    let panel = json!({
        "id": "mini.shuffle.v1", "revision": "1", "source": source, "modes": modes, "kind": "panel",
        "facts": rack_units, "part_number": "MINI-SHUFFLE",
        "interfaces": {"front": iface(&front_refs, "lane", true), "back": iface(&back_refs, "lane", true)},
        "panel": {"front": front, "back": back, "strand_continuity": "identity",
                  "wiring": {"type": "shuffle", "mapping": [0, 2, 1, 3]}},
        "lane_groups": front.iter().chain(back.iter()).map(|t| json!({"id": t, "terminals": [t]})).collect::<Vec<_>>(),
        "terminals": panel_terminals,
    });
    let lead = json!({
        "id": "mini.lead.v1", "revision": "1", "source": source, "modes": modes, "kind": "cable",
        "part_number": "MINI-LEAD",
        "facts": {"length": {"unit": "millimeters", "value": {"literal": 100}}},
        "cable": {"medium": "copper",
                  "positions": {"literal": if lead_without_ground { 2 } else { jst_positions }}},
        "interfaces": {"a": iface(&["a"], "link", false), "b": iface(&["b"], "link", false)},
        "terminals": [term("a", behind, None, None), term("b", behind, None, None)],
    });
    let rack = json!({"id": "mini.rack.v1", "revision": "1", "source": source, "modes": [],
                      "kind": "rack", "facts": rack_units});
    json!({"format": "computwin.specifications.v1", "connectors": connectors,
           "components": [switch, trunk, panel, lead, rack]})
}

const TRUNK_LIBRARY: &str = r#"
(* blackbox, rt_spec="mini.cmod.v1" *)
module cmod(inout wire [1:0] down, up); endmodule
(* blackbox, rt_spec="mini.trunk.v1" *)
module trunk(inout wire [1:0] a, inout wire [0:0] b, inout wire [0:0] c); endmodule
(* blackbox, rt_spec="mini.shuffle.v1" *)
module shuffle(inout wire [3:0] front, back); endmodule
(* blackbox, rt_spec="mini.lead.v1" *)
module lead(inout wire a, b); endmodule
(* rt_spec="mini.rack.v1" *)
module hall;
    wire [1:0] l0u, l1u, s0d, s1d, l0d, l1d, s0u, s1u;
    wire [3:0] pf, pb;
    cmod leaf0(.down(l0d), .up(l0u));
    cmod leaf1(.down(l1d), .up(l1u));
    cmod spine0(.down(s0d), .up(s0u));
    cmod spine1(.down(s1d), .up(s1u));
    trunk t0(.a(l0u), .b(BRANCH0), .c(BRANCH1));
    trunk t1(.a(l1u), .b(BRANCH2), .c(BRANCH3));
"#;

fn trunk_design(reach: Reach) -> String {
    let (branches, tail) = match reach {
        Reach::ThroughPanel => (
            ["pf[0]", "pf[1]", "pf[2]", "pf[3]"],
            "    shuffle sh(.front(pf), .back(pb));\n    lead k00(.a(pb[0]), .b(s0d[0]));\n    lead k01(.a(pb[1]), .b(s0d[1]));\n    lead k10(.a(pb[2]), .b(s1d[0]));\n    lead k11(.a(pb[3]), .b(s1d[1]));\n",
        ),
        Reach::Direct => (
            ["s0d[0]", "s1d[0]", "s0d[1]", "s1d[1]"],
            "    lead kk(.a(l0d[0]), .b(l1d[0]));\n",
        ),
    };
    let mut body = TRUNK_LIBRARY.to_owned();
    for (i, branch) in branches.iter().enumerate() {
        body = body.replace(&format!("BRANCH{i}"), branch);
    }
    format!("{body}{tail}endmodule\nmodule design; hall h(); endmodule\n")
}

fn compile_trunk(reach: Reach, specs: Value) -> anyhow::Result<CopperModel> {
    compile_trunk_with(reach, specs, true)
}

/// `spine_tier`: the spines take their own switch tier by a constraint (a saved model cannot
/// hold two tiers of one specification yet, RT-ARCH-970).
fn compile_trunk_with(reach: Reach, specs: Value, spine_tier: bool) -> anyhow::Result<CopperModel> {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), trunk_design(reach)).unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        if spine_tier {
            "set_property RT_SWITCH_TIER spine [get_cells h/spine0]\nset_property RT_SWITCH_TIER spine [get_cells h/spine1]\n"
        } else {
            ""
        },
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": ["constraints.tcl"],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    build_copper_entry(&dir.path().join("design.v"))
}

const STRAND_REFUSAL: &str = "passive path changes strand count or cable medium";

/// The leg's strands are the lane's positions on the branch connector: three with a ground.
#[test]
fn a_harness_leg_across_a_copper_panel_on_a_connector_with_a_ground_composes() {
    let model = compile_trunk(Reach::ThroughPanel, trunk_specs(true, false))
        .unwrap_or_else(|error| panic!("{error:#}"));
    // Each leaf's two legs reach two spines through the panel: four composed paths.
    assert_eq!(model.fabric.connections.len(), 4);
    assert!(model.fabric.connections.iter().all(|c| c.positions == 3));
}

/// Controls: the same legs straight on the spine ports, and the same design on 2-position
/// connectors through the panel, both compose today.
#[test]
fn the_controls_of_the_ground_leg_still_compose() {
    let direct = compile_trunk(Reach::Direct, trunk_specs(true, false))
        .unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(direct.fabric.connections.len(), 5);
    let two = compile_trunk(Reach::ThroughPanel, trunk_specs(false, false))
        .unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(two.fabric.connections.len(), 4);
    assert!(two.fabric.connections.iter().all(|c| c.positions == 2));
}

/// A path that really changes its strand count stays refused with the same words: a 3-position
/// leg joined across the panel to a 2-position lead.
#[test]
fn a_three_position_leg_joined_to_a_two_position_lead_is_still_refused() {
    let error = compile_trunk(Reach::ThroughPanel, trunk_specs(true, true))
        .err()
        .map(|error| format!("{error:#}"))
        .expect("a path of 3 strands then 2 strands must be refused");
    assert!(error.contains(STRAND_REFUSAL), "{error}");
}

/// One link per port, one strand count: a leaf with a 3-position lead on `p0` and harness legs
/// on `p2`, `p3` has every connection on the same three strands, so every port has one degree.
#[test]
fn the_links_of_a_leaf_with_a_lead_and_harness_legs_have_one_strand_count() {
    let model = compile_trunk(Reach::Direct, trunk_specs(true, false))
        .unwrap_or_else(|error| panic!("{error:#}"));
    let counts: BTreeSet<u32> = model
        .fabric
        .connections
        .iter()
        .map(|c| u32::from(c.positions))
        .collect();
    assert_eq!(
        counts,
        BTreeSet::from([3]),
        "{:?}",
        model.fabric.connections
    );
}

/// The model's own admission accepts a 3-position leg and refuses a leg whose strands disagree
/// with the branch it lands on, with the words it always had.
#[test]
fn the_model_admits_a_three_position_leg_and_refuses_a_leg_that_disagrees_with_its_branch() {
    let model = compile_trunk(Reach::Direct, trunk_specs(true, false))
        .unwrap_or_else(|error| panic!("{error:#}"));
    let catalog = model.fabric.checked_connector_catalog().unwrap();
    fabric_model::cable_assembly::validate_cable_assemblies(&model.fabric, &catalog)
        .unwrap_or_else(|error| panic!("{error}"));
    let mut tampered = model.fabric.clone();
    let leg = tampered
        .connections
        .iter_mut()
        .find(|c| c.segment_cable_ids == ["h/t0"])
        .expect("a leg of the first harness");
    assert_eq!(leg.positions, 3);
    leg.positions = 2;
    let error = fabric_model::cable_assembly::validate_cable_assemblies(&tampered, &catalog)
        .expect_err("a leg of 2 strands on a 3-position branch");
    assert!(
        error.contains("contradicts cable assembly h/t0 medium, length or two-strand active pair"),
        "{error}"
    );
}

/// The saved model reloads: the reload check takes the leg's strands from its branch.
#[test]
fn a_three_position_harness_design_survives_its_save_and_reload() {
    for reach in [Reach::Direct, Reach::ThroughPanel] {
        let model = compile_trunk_with(reach, trunk_specs(true, false), false)
            .unwrap_or_else(|error| panic!("{error:#}"));
        let reloaded_fabric = if let Some(archive) = &model.archive {
            let (_, db) =
                fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
            fabric_engine::model_store::physical::load_primary(&db)
                .unwrap()
                .fabric()
                .unwrap()
        } else {
            fabric_engine::model_store::StoredModel::new(model.stored.model.clone())
                .unwrap()
                .fabric()
                .unwrap()
        };
        assert_eq!(reloaded_fabric.connections, model.fabric.connections);
        let catalog = reloaded_fabric.checked_connector_catalog().unwrap();
        fabric_model::cable_assembly::validate_cable_assemblies(&reloaded_fabric, &catalog)
            .unwrap_or_else(|error| panic!("{error}"));
    }
}

/// The model's admission refuses a leg that lands on no branch terminal of its assembly, with
/// words of its own naming the leg and the assembly, whatever its positions are.
#[test]
fn the_model_refuses_a_leg_that_lands_on_no_branch_terminal() {
    let model = compile_trunk(Reach::Direct, trunk_specs(true, false))
        .unwrap_or_else(|error| panic!("{error:#}"));
    let catalog = model.fabric.checked_connector_catalog().unwrap();
    for positions in [2, 3, 6] {
        let mut tampered = model.fabric.clone();
        for assembly in tampered.cable_assemblies.iter_mut() {
            for terminal in assembly.terminals.iter_mut().skip(1) {
                terminal.role = fabric_model::cable_assembly::AssemblyTerminalRole::MergeInput;
            }
        }
        for connection in tampered.connections.iter_mut() {
            if connection.segment_cable_ids == ["h/t0"] {
                connection.positions = positions;
            }
        }
        let error = fabric_model::cable_assembly::validate_cable_assemblies(&tampered, &catalog)
            .expect_err("a leg that lands on no branch terminal");
        assert!(
            error.contains("lands on no branch terminal of cable assembly h/t0"),
            "positions {positions}: {error}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// RT-ARCH-1004: a straight multi-lane copper cable between a device's multi-lane header and a
// panel's lane face.
//
// One authoring is accepted: a plain cable with two whole lane faces (two lane groups) of as many
// lanes as the connector has active pairs. Each lane is its own link and the panel's lane mapping
// applies per lane. The harness spelling of the same cable names that form.

const STRAIGHT_LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.straight.v1" *)
module straight(inout wire [1:0] a, inout wire [1:0] b); endmodule
(* blackbox, rt_spec = "fixture.panel4.v1" *)
module panel4(inout wire [3:0] front, inout wire [3:0] back); endmodule
"#;

/// Two leaf headers into the panel's two front faces by straight cables, the panel's two back
/// faces on two spine headers by straight cables.
const STRAIGHT_DESIGN: &str = r#"
(* rt_spec = "fixture.rack.v1" *)
module hall;
    wire [1:0] l0, l1, s0, s1;
    wire [3:0] pf, pb;
    host2 leaf0(.f0(l0));
    host2 leaf1(.f0(l1));
    host2 spine0(.f0(s0));
    host2 spine1(.f0(s1));
    straight t0(.a(l0), .b(pf[1:0]));
    straight t1(.a(l1), .b(pf[3:2]));
    panel4 sh(.front(pf), .back(pb));
    straight u0(.a(pb[1:0]), .b(s0));
    straight u1(.a(pb[3:2]), .b(s1));
endmodule
module design; hall h(); endmodule
"#;

/// The straight cable: two whole faces `a` and `b` of two lanes on `connector` (six positions).
fn straight_cable(connector: &str) -> Value {
    let mut cable = cable(
        "fixture.straight.v1",
        "copper",
        &[("a", connector, 2), ("b", connector, 2)],
        &[],
        vec![],
    );
    let object = cable.as_object_mut().unwrap();
    object.remove("breakouts");
    object["cable"].as_object_mut().unwrap().remove("assembly");
    cable
}

/// A panel of two faces per side (two lanes each) on the authored connector: front terminal `i`
/// meets back terminal `mapping[i]`.
fn lane_panel(mapping: &[u32]) -> Value {
    let n = mapping.len();
    let fronts = names("f", n);
    let backs = names("b", n);
    let terminals: Vec<Value> = ["f", "b"]
        .iter()
        .flat_map(|prefix| {
            (0..n).map(move |i| {
                json!({"id": format!("{prefix}{i}"), "modes": ["eth50"], "connector": "Hdr2",
                       "lane_group": format!("{}{}", prefix.to_uppercase(), i / 2)})
            })
        })
        .collect();
    let groups: Vec<Value> = ["f", "b"]
        .iter()
        .flat_map(|prefix| {
            (0..n / 2).map(move |g| {
                json!({"id": format!("{}{g}", prefix.to_uppercase()),
                       "terminals": [format!("{prefix}{}", 2 * g), format!("{prefix}{}", 2 * g + 1)]})
            })
        })
        .collect();
    json!({
        "id": format!("fixture.panel{n}.v1"), "revision": "1", "kind": "panel", "source": source(),
        "part_number": "FIXTURE-LANE-PANEL", "modes": modes(),
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
        "interfaces": {"front": interface(&fronts, true), "back": interface(&backs, true)},
        "panel": {"front": fronts, "back": backs, "strand_continuity": "identity",
                  "wiring": {"type": "shuffle", "mapping": mapping}},
        "lane_groups": groups, "terminals": terminals,
    })
}

fn straight_specs(connector: &str) -> Value {
    file(vec![
        host("fixture.host2.v1", "Hdr2", 2),
        straight_cable(connector),
        lane_panel(&[0, 2, 1, 3]),
        json!({"id": "fixture.rack.v1", "revision": "1", "source": source(), "modes": [],
               "kind": "rack",
               "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}}),
    ])
}

fn compile_straight(specs: Value) -> anyhow::Result<CopperModel> {
    compile(&format!("{STRAIGHT_LIBRARY}{STRAIGHT_DESIGN}"), specs)
}

/// The straight cable builds. Each lane is its own link, and the panel's transpose applies per
/// lane: lane `l` of leaf `g` reaches lane `g` of spine `l`.
#[test]
fn a_straight_multilane_copper_cable_builds_with_one_link_per_lane_through_a_panel() {
    let model =
        compile_straight(straight_specs("Hdr2")).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(
        legs(&model),
        pairs(&[
            ("h/leaf0/l0", "h/spine0/l0"),
            ("h/leaf0/l1", "h/spine1/l0"),
            ("h/leaf1/l0", "h/spine0/l1"),
            ("h/leaf1/l1", "h/spine1/l1"),
        ])
    );
    // By formula: leaves times lanes per header.
    assert_eq!(model.fabric.connections.len(), 2 * 2);
    // Every lane carries the positions of the connector split over its lanes (a pair and a
    // ground: six positions over two lanes).
    assert!(model
        .fabric
        .connections
        .iter()
        .all(|c| { c.medium == fabric_model::CableMedium::Copper && c.positions == 6 / 2 }));
    // Four physical cables of two connector ends each.
    let cables: BTreeSet<_> = model
        .fabric
        .connectors
        .iter()
        .filter_map(|c| c.authored_cable_id.clone())
        .collect();
    assert_eq!(cables.len(), 4);
    assert_eq!(model.fabric.connectors.len(), 4 * 2);
    // The saved model reloads and its reopen check recomputes the lane faces.
    let reloaded_fabric = if let Some(archive) = &model.archive {
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap()
    } else {
        fabric_engine::model_store::StoredModel::new(model.stored.model.clone())
            .unwrap()
            .fabric()
            .unwrap()
    };
    assert_eq!(reloaded_fabric.connections, model.fabric.connections);
    // Every leaf and spine header records its one face of two lanes; the panel records none.
    let recorded: Vec<_> = model
        .fabric
        .device_hardware_facts
        .values()
        .flat_map(|facts| &facts.port_capacity_partitions)
        .map(|p| p.faces.clone())
        .collect();
    assert_eq!(recorded, vec![vec![2]; 4]);
    // The physical routes (the validator `validate` runs) agree with the lowering.
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{error}"));
}

/// The panel's lane mapping decides the lane each lane reaches: the identity panel joins lane `l`
/// of leaf `g` to lane `l` of spine `g`.
#[test]
fn the_panel_lane_mapping_applies_per_lane_of_a_straight_cable() {
    let mut specs = straight_specs("Hdr2");
    specs["components"][2] = lane_panel(&[0, 1, 2, 3]);
    let model = compile_straight(specs).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(
        legs(&model),
        pairs(&[
            ("h/leaf0/l0", "h/spine0/l0"),
            ("h/leaf0/l1", "h/spine0/l1"),
            ("h/leaf1/l0", "h/spine1/l0"),
            ("h/leaf1/l1", "h/spine1/l1"),
        ])
    );
}

/// The harness spelling of the same cable (a breakout per lane and a strand map between two
/// connector ends) is refused, and the refusal names the accepted form.
#[test]
fn a_two_ended_harness_names_the_straight_cable_instead() {
    let mut specs = straight_specs("Hdr2");
    specs["components"][1] = two_ended_cable();
    specs["components"][1]["id"] = json!("fixture.straight.v1");
    rejects(
        &format!("{STRAIGHT_LIBRARY}{STRAIGHT_DESIGN}"),
        specs,
        "a plain cable with two whole lane faces (RT-ARCH-1004)",
    );
}

const SPINE_LEAD_LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.straight.v1" *)
module straight(inout wire [1:0] a, inout wire [1:0] b); endmodule
(* blackbox, rt_spec = "fixture.panel2.v1" *)
module panel2(inout wire [1:0] front, inout wire [1:0] back); endmodule
"#;

/// The XIAO shape in two lanes: a leaf header, a straight trunk, a panel face with a lane
/// transpose, a spine lead (a harness from a two-lane common end to two one-lane branches) and
/// two tray ports.
const SPINE_LEAD_DESIGN: &str = r#"
(* rt_spec = "fixture.rack.v1" *)
module hall;
    wire [1:0] l0, pf, pb;
    wire [0:0] s0, s1;
    host2 leaf(.f0(l0));
    host1 spine0(.f0(s0));
    host1 spine1(.f0(s1));
    straight t(.a(l0), .b(pf));
    panel2 sh(.front(pf), .back(pb));
    cable_2_1x2 lead(.a(pb), .b(s0), .c(s1));
endmodule
module design; hall h(); endmodule
"#;

fn spine_lead_specs() -> Value {
    file(vec![
        host("fixture.host2.v1", "Hdr2", 2),
        host("fixture.host1.v1", "Hdr1", 1),
        straight_cable("Hdr2"),
        lane_panel(&[1, 0]),
        breakout_cable(),
        json!({"id": "fixture.rack.v1", "revision": "1", "source": source(), "modes": [],
               "kind": "rack",
               "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}}),
    ])
}

/// The stored fixture `spine-lead-panel` is this case, which the CLI artifact test exports
/// (RT-ARCH-1006).
#[test]
fn the_spine_lead_fixture_matches_the_case() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/spine-lead-panel");
    if std::env::var_os("RT_WRITE_FIXTURE").is_some() {
        fs::create_dir_all(&fixture).unwrap();
        let devices = serde_json::to_string_pretty(&spine_lead_specs()).unwrap() + "\n";
        fs::write(fixture.join("devices.json"), devices).unwrap();
        fs::write(
            fixture.join("design.v"),
            format!("{LIBRARY}{SPINE_LEAD_LIBRARY}{SPINE_LEAD_DESIGN}"),
        )
        .unwrap();
    }
    let stored: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    assert_eq!(stored, spine_lead_specs());
    assert_eq!(
        fs::read_to_string(fixture.join("design.v")).unwrap(),
        format!("{LIBRARY}{SPINE_LEAD_LIBRARY}{SPINE_LEAD_DESIGN}")
    );
}

/// One lane end to end through the trunk (a straight lane cable), the panel's transpose and the
/// spine lead (a harness hop behind a multi-lane panel face) lands on the right tray port, with
/// the same strands the lead's branches carry; the route validator traces it.
#[test]
fn one_lane_runs_through_trunk_panel_transpose_and_spine_lead_to_the_right_tray_port() {
    let specs = spine_lead_specs();
    let model = compile(&format!("{SPINE_LEAD_LIBRARY}{SPINE_LEAD_DESIGN}"), specs)
        .unwrap_or_else(|error| panic!("{error:#}"));
    // Front lane 0 meets back lane 1 and back lane 0 meets front lane 1; the lead's leg `i`
    // takes common lane `i` to its branch `i`.
    assert_eq!(
        legs(&model),
        pairs(&[("h/leaf/l0", "h/spine1/l0"), ("h/leaf/l1", "h/spine0/l0"),])
    );
    assert!(model.fabric.connections.iter().all(|c| c.positions == 3));
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{error}"));
}

/// Only a bare lane face records its lane grouping: a link-granular partition of one cage per
/// slice on the same two-lane connector stays in link mode (`faces` empty, so no route of it is
/// read as lanes), beside a lane partition that records its one face of two lanes.
#[test]
fn a_link_granular_multi_cage_partition_keeps_link_mode_beside_a_lane_face() {
    let mut leaf = host("fixture.mixed.v1", "Hdr2", 2);
    let links = names("k", 4);
    let object = leaf.as_object_mut().unwrap();
    for (i, link) in links.iter().enumerate() {
        object["terminals"].as_array_mut().unwrap().push(json!({
            "id": link, "logical_index": 2 + i, "modes": ["eth50"], "connector": "Hdr2"}));
    }
    object["interfaces"].as_object_mut().unwrap().insert(
        "k".into(),
        json!({"direction": "inout", "granularity": "link",
               "binding": {"kind": "fixed", "terminals": links}, "required": false}),
    );
    object["port_capacity_partitions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
        "id": "cages", "form_factor": "Hdr2", "capacity_bps": 50_000_000_000u64 * 4,
        "slices": links.iter().map(|t| json!({"terminal": t, "capacity_bps": 50_000_000_000u64}))
            .collect::<Vec<_>>(),
        "lane_mapping_unknown": "fixture electrical lane map is not modeled"}));
    let body = "(* blackbox, rt_spec = \"fixture.mixed.v1\" *)\n\
                module mixed(inout wire [1:0] f0, inout wire [3:0] k); endmodule\n\
                module design; wire [1:0] w; wire [3:0] kw; mixed m(.f0(w), .k(kw)); endmodule\n";
    let model = compile(body, file(vec![leaf])).unwrap_or_else(|error| panic!("{error:#}"));
    let facts = &model.fabric.device_hardware_facts["m"];
    let faces = |id: &str| {
        facts
            .port_capacity_partitions
            .iter()
            .find(|p| p.id == format!("m/{id}"))
            .unwrap_or_else(|| panic!("{id}"))
            .faces
            .clone()
    };
    assert_eq!(faces("cage0"), vec![2]);
    assert!(faces("cages").is_empty(), "link ports stay link ports");
}

/// A lane face whose lanes are not the active pairs of its connector is refused by the lane
/// groups' own check.
#[test]
fn a_straight_cable_of_the_wrong_lane_count_is_refused() {
    let mut specs = straight_specs("Hdr1");
    specs["components"][1]["cable"]["positions"] = json!({"literal": 3});
    rejects(
        &format!("{STRAIGHT_LIBRARY}{STRAIGHT_DESIGN}"),
        specs,
        "lane group a has 2 lanes but connector Hdr1 carries 1",
    );
}

// ---------------------------------------------------------------------------------------------
// RT-ARCH-1000: a plug that populates some lanes of a multi-lane face.

const LEAD_BODY: &str = r#"
(* blackbox, rt_spec = "fixture.lead.v1" *)
module lead_cable(inout wire [1:0] a, inout wire [0:0] b); endmodule
module design;
    wire [1:0] face;
    wire [0:0] tray;
    host2 spine(.f0(face));
    host1 mgmt(.f0(tray));
    lead_cable lead(.a(face), .b(tray));
endmodule
"#;

/// The management lead: a two-lane Hdr2 plug whose lane 1 only is wired to a one-lane Hdr1.
fn lead_cable() -> Value {
    let mut cable = cable(
        "fixture.lead.v1",
        "copper",
        &[("a", "Hdr2", 2), ("b", "Hdr1", 1)],
        &[("b", 0)],
        vec![
            strand(("a", 1), ("b", 1)),
            strand(("a", 3), ("b", 0)),
            strand(("a", 5), ("b", 2)),
        ],
    );
    cable["breakouts"] = json!([{"id": "lane1", "upstream": "a1", "downstream": ["b0"]}]);
    // Three wired conductors of the plug's six positions.
    cable["cable"]["positions"] = json!({"literal": 3});
    cable
}

fn lead_specs(cable: Value) -> Value {
    file(vec![
        host("fixture.host2.v1", "Hdr2", 2),
        host("fixture.host1.v1", "Hdr1", 1),
        cable,
    ])
}

/// The refusals that remain name the accepted form: a plain cable of unequal ends, a lane wired
/// in one position only, and a conductor count that is not the strand map's.
#[test]
fn the_partial_plug_refusals_name_the_accepted_form() {
    let mut plain = lead_cable();
    plain.as_object_mut().unwrap().remove("breakouts");
    plain["cable"].as_object_mut().unwrap().remove("assembly");
    rejects(
        LEAD_BODY,
        lead_specs(plain),
        "a plug that populates some lanes of a face, or ends of different sizes, is a harness whose common end is the plug (RT-ARCH-1000)",
    );
    let mut half = lead_cable();
    half["cable"]["assembly"]["strands"] = json!([
        strand(("a", 1), ("b", 1)),
        strand(("a", 4), ("b", 0)),
        strand(("a", 5), ("b", 2)),
    ]);
    rejects(
        LEAD_BODY,
        lead_specs(half),
        "a lane is wired in both positions or in none",
    );
    let mut miscounted = lead_cable();
    miscounted["cable"]["positions"] = json!({"literal": 4});
    rejects(
        LEAD_BODY,
        lead_specs(miscounted),
        "strand count 4 disagrees with its strand map of 3 strands",
    );
}

/// The checked-in fixture (`fabric-cli` builds its artifacts) is the case the tests build.
#[test]
fn the_partial_plug_fixture_matches_the_case() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/partial-plug");
    let stored: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    assert_eq!(stored, lead_specs(lead_cable()));
    assert_eq!(
        fs::read_to_string(fixture.join("design.v")).unwrap(),
        format!("{LIBRARY}{LEAD_BODY}")
    );
}

/// The same plug on a panel face: leaf header -> straight trunk -> panel face -> the lead's plug
/// on the back face, lane 1 populated. Lane 1 of the leaf reaches the tray port; lane 0 ends on
/// the plug's empty lane and is no link.
#[test]
fn a_plug_on_one_lane_of_a_panel_face_is_one_link() {
    const BODY: &str = r#"
(* blackbox, rt_spec = "fixture.straight.v1" *)
module straight(inout wire [1:0] a, inout wire [1:0] b); endmodule
(* blackbox, rt_spec = "fixture.panel2.v1" *)
module panel2(inout wire [1:0] front, inout wire [1:0] back); endmodule
(* blackbox, rt_spec = "fixture.lead.v1" *)
module lead_cable(inout wire [1:0] a, inout wire [0:0] b); endmodule
(* rt_spec = "fixture.rack.v1" *)
module hall;
    wire [1:0] l0, pf, pb;
    wire [0:0] tray;
    host2 leaf(.f0(l0));
    host1 mgmt(.f0(tray));
    straight t(.a(l0), .b(pf));
    panel2 sh(.front(pf), .back(pb));
    lead_cable lead(.a(pb), .b(tray));
endmodule
module design; hall h(); endmodule
"#;
    let specs = file(vec![
        host("fixture.host2.v1", "Hdr2", 2),
        host("fixture.host1.v1", "Hdr1", 1),
        straight_cable("Hdr2"),
        lane_panel(&[0, 1]),
        lead_cable(),
        json!({"id": "fixture.rack.v1", "revision": "1", "source": source(), "modes": [],
               "kind": "rack",
               "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}}),
    ]);
    let model = compile(BODY, specs).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(legs(&model), pairs(&[("h/leaf/l1", "h/mgmt/l0")]));
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{error}"));
}

/// The plug populates lane 1 of the two-lane header and nothing else: one link, from the
/// header's lane 1 to the tray port; lane 0 stays empty (no link, no stand-in).
#[test]
fn a_plug_on_one_lane_of_a_device_header_is_one_link() {
    let model =
        compile(LEAD_BODY, lead_specs(lead_cable())).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(legs(&model), pairs(&[("spine/l1", "mgmt/l0")]));
    assert_eq!(model.fabric.cable_assemblies.len(), 1);
    // The saved model reloads and its reopen check holds.
    let reloaded_fabric = if let Some(archive) = &model.archive {
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap()
    } else {
        fabric_engine::model_store::StoredModel::new(model.stored.model.clone())
            .unwrap()
            .fabric()
            .unwrap()
    };
    assert_eq!(reloaded_fabric.connections, model.fabric.connections);
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{error}"));
}
