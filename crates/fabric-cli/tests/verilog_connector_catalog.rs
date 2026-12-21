//! RT-ARCH-740 / RT-ARCH-799: a design that authors a connector catalog validates, builds and
//! traces through the CLI, and the model it builds carries the catalog it was checked against.
//! JTAG and USB are ordinary entries of that catalog. The parts are illustrative, not vendor facts.
use fabric_engine::model_store::{self, Seal, StoredModel, MODEL_FILE, SEAL_FILE};
use fabric_model::authored_connectors::AuthoredConnector;
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn interface(terminal: &str) -> Value {
    json!({"direction": "inout", "granularity": "link",
           "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
}

fn write_design(dir: &Path, connectors: Value) {
    let source = json!({"title": "Illustrative fixture", "reference": "fixture", "revision": "1"});
    let modes = json!([{"id": "eth1g", "protocol": "ethernet",
                        "rate_bps": {"literal": 1_000_000_000u64}, "lanes": {"literal": 1}}]);
    let terminal = |id: &str, connector: &str| json!({"id": id, "logical_index": 0, "modes": ["eth1g"], "connector": connector});
    let switch = json!({"id": "fx.switch.v1", "revision": "1", "kind": "switch",
        "switch_tier": "leaf", "source": source, "interfaces": {"q": interface("t0")},
        "terminals": [terminal("t0", "JtagReceptacle")], "modes": modes,
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}});
    let card = json!({"id": "fx.card.v1", "revision": "1", "kind": "component",
        "source": source, "interfaces": {"q": interface("s0")},
        "terminals": [{"id": "s0", "modes": ["eth1g"], "connector": "JtagReceptacle"}],
        "modes": modes, "facts": {}});
    let mut computer = switch.clone();
    computer["id"] = json!("fx.computer.v1");
    computer["kind"] = json!("computer");
    computer.as_object_mut().unwrap().remove("switch_tier");
    computer["interfaces"] = json!({"u": interface("t0")});
    computer["terminals"][0]["export"] = json!({"instance": ["k"], "interface": "q", "bit": 0});
    let cable = json!({"id": "fx.cable.v1", "revision": "1", "kind": "cable", "source": source,
        "interfaces": {"a": interface("a"), "b": interface("b")},
        "terminals": [{"id": "a", "modes": ["eth1g"], "connector": "JtagPlug"},
                      {"id": "b", "modes": ["eth1g"], "connector": "JtagPlug"}],
        "modes": modes,
        "cable": {"medium": "copper", "positions": {"literal": 5}},
        "facts": {"length": {"value": {"literal": 300}, "unit": "millimeters"}}});
    let mut specs = json!({"format": "computwin.specifications.v1",
                           "components": [switch, card, computer, cable]});
    if !connectors.is_null() {
        specs["connectors"] = connectors;
    }
    fs::write(dir.join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.join("design.v"),
        r#"
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.card.v1" *) module card(inout wire q); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.computer.v1" *)
module host(inout wire u);
    card k(.q(u));
endmodule
module design;
    wire x, y;
    sw s(.q(x));
    host h(.u(y));
    cable c(.a(x), .b(y));
endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
}

/// A five-pin JTAG header pair (TCK, TMS, TDI, TDO, GND): ordinary catalog entries.
fn jtag_catalog() -> Value {
    let contacts = json!([{"position": 0, "function": "tck"}, {"position": 1, "function": "tms"},
        {"position": 2, "function": "tdi"}, {"position": 3, "function": "tdo"},
        {"position": 4, "function": "ground"}]);
    json!([
        {"id": "JtagPlug", "kind": "electrical", "positions": 5,
         "mates_with": ["JtagReceptacle"], "contacts": contacts},
        {"id": "JtagReceptacle", "kind": "electrical", "positions": 5,
         "mates_with": ["JtagPlug"], "contacts": contacts}
    ])
}

fn run(args: &[&std::ffi::OsStr]) -> (i32, String) {
    run_command(Command::new(env!("CARGO_BIN_EXE_computwin")).args(args))
}

fn run_command(command: &mut Command) -> (i32, String) {
    let output = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code().expect("exited by signal"), text)
}

fn sealed_model(graph: &Path) -> StoredModel {
    let seal = Seal::from_json(&fs::read(graph.join(SEAL_FILE)).unwrap()).unwrap();
    model_store::read_sealed(&graph.join(MODEL_FILE), &seal).unwrap()
}

fn detached_jtag(dir: &Path, catalog: Value) -> Vec<AuthoredConnector> {
    let source = dir.join("source");
    fs::create_dir(&source).unwrap();
    write_design(&source, catalog.clone());
    let design = source.join("design.json");
    let (code, text) = run(&["validate".as_ref(), design.as_os_str()]);
    assert_eq!(code, 0, "{text}");
    let expected: Vec<AuthoredConnector> = serde_json::from_value(catalog).unwrap();

    let graph = dir.join("jtag.graph");
    let (code, text) = run(&[
        "build".as_ref(),
        design.as_os_str(),
        "-o".as_ref(),
        graph.as_os_str(),
    ]);
    assert_eq!(code, 0, "{text}");
    let (anchored_seal, _) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&design, &anchored_seal);

    let retired = dir.join("retired");
    fs::rename(&source, &retired).unwrap();
    let saved = sealed_model(&graph);
    assert_eq!(saved.fabric().unwrap().authored_connectors, expected);
    let actual: Vec<AuthoredConnector> =
        serde_json::from_value(saved.model.root_facts["authored_connectors"].clone()).unwrap();
    assert_eq!(actual, expected);

    let (code, text) = run_command(
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .env("COMPUTWIN_YOSYS", dir.join("unavailable-yosys"))
            .arg("trace")
            .arg(&graph)
            .args(["--from", "s/t0", "--to", "h/t0"]),
    );
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("cable=c medium=copper"), "{text}");
    actual
}

#[test]
fn a_design_authored_jtag_pair_validates_builds_and_traces() {
    let dir = tempfile::tempdir().unwrap();
    detached_jtag(dir.path(), jtag_catalog());
}

#[test]
fn a_changed_jtag_contact_assignment_survives_source_retirement() {
    let dir = tempfile::tempdir().unwrap();
    let mut catalog = jtag_catalog();
    for connector in catalog.as_array_mut().unwrap() {
        connector["contacts"][2]["function"] = json!("tdo");
        connector["contacts"][3]["function"] = json!("tdi");
    }
    let actual = detached_jtag(dir.path(), catalog);
    let original: Vec<AuthoredConnector> = serde_json::from_value(jtag_catalog()).unwrap();
    for (current, previous) in actual.iter().zip(original) {
        assert_ne!(current.contacts, previous.contacts);
    }
}

#[test]
fn the_same_design_without_its_catalog_is_rejected_naming_the_catalog() {
    let dir = tempfile::tempdir().unwrap();
    write_design(dir.path(), Value::Null);
    let (code, text) = run(&[
        "validate".as_ref(),
        dir.path().join("design.json").as_os_str(),
    ]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("uses unknown connector 'JtagPlug'"), "{text}");
    assert!(text.contains("design's connector catalog"), "{text}");
    let graph = dir.path().join("rejected.graph");
    let (code, text) = run(&[
        "build".as_ref(),
        dir.path().join("design.json").as_os_str(),
        "-o".as_ref(),
        graph.as_os_str(),
    ]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("uses unknown connector 'JtagPlug'"), "{text}");
    assert!(!graph.join(MODEL_FILE).exists());
}

#[test]
fn a_malformed_catalog_is_rejected_naming_the_file_and_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let mut catalog = jtag_catalog();
    catalog[0]["positions"] = json!(3);
    write_design(dir.path(), catalog);
    let (code, text) = run(&[
        "validate".as_ref(),
        dir.path().join("design.json").as_os_str(),
    ]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("devices.json: connector `JtagPlug`"),
        "{text}"
    );
}

/// RT-ARCH-740: a copper harness breakout whose ends are authored connectors builds through the
/// CLI, and what the product writes names those connectors: the model carries the assembly's
/// terminals with their connector types, and the cable is listed. The fixture is the one
/// `verilog_authored_copper` builds in the engine.
#[test]
fn an_authored_copper_breakout_builds_and_the_model_names_its_connectors() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/authored-copper");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let graph = dir.path().join("breakout.graph");
    let (code, text) = run(&[
        "build".as_ref(),
        dir.path().join("design.json").as_os_str(),
        "-o".as_ref(),
        graph.as_os_str(),
    ]);
    assert_eq!(code, 0, "{text}");
    let (anchored_seal, _) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&dir.path().join("design.json"), &anchored_seal);
    for name in ["design.v", "design.json", "devices.json"] {
        fs::remove_file(dir.path().join(name)).unwrap();
    }

    let saved = sealed_model(&graph);
    let saved_assemblies = saved.fabric().unwrap().cable_assemblies;
    let records =
        fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(saved)).unwrap();
    let assembly = records.cable_assembly("harness").unwrap().unwrap().assembly;
    assert_eq!(
        serde_json::to_value([&assembly]).unwrap(),
        serde_json::to_value(saved_assemblies).unwrap()
    );
    assert_eq!(
        assembly
            .terminals
            .iter()
            .map(|terminal| terminal.connector_type.as_deref())
            .collect::<Vec<_>>(),
        [Some("Hdr2"), Some("Hdr1"), Some("Hdr1")]
    );
    let (code, text) = run(&[
        "target".as_ref(),
        "query".as_ref(),
        graph.as_os_str(),
        "--operation".as_ref(),
        "list".as_ref(),
        "--arguments".as_ref(),
        "{\"kinds\":[\"cable\"]}".as_ref(),
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("cable  harness"), "{text}");
}
