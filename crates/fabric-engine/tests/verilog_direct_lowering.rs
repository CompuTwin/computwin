#![cfg(feature = "verilog")]
//! RT-ARCH-122: native lowering reads only the declared manifest, specifications,
//! constraints and the elaborated HDL dependency closure. Reference YAML, stale
//! HDL, materialized dumps and undeclared scripts beside the project are never
//! read, so they cannot change the model. The structural half of this proof is
//! `cargo tree -p fabric-engine --no-default-features --features verilog -e normal`
//! containing no `fabric-expand` (recorded in the RT-122 receipt).
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_project(into: &Path) {
    let source = root().join("examples/designs/minimal-leaf-spine");
    fs::create_dir_all(into.join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(source.join(file), into.join(file)).unwrap();
    }
    for library in ["devices/fabric.v", "topologies/leaf_spine.v"] {
        fs::copy(
            root().join("libraries").join(library),
            into.join("lib").join(library.rsplit('/').next().unwrap()),
        )
        .unwrap();
    }
    fs::copy(
        root().join("specifications/illustrative.json"),
        into.join("spec.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        into.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
}

/// Plant every kind of tempting undeclared input next to the project.
fn plant_decoys(dir: &Path) {
    fs::write(
        dir.join("design.intent.yaml"),
        "kind: intent\nversion: '1'\nname: decoy\nendpoints:\n  count: 8\n",
    )
    .unwrap();
    // A conflicting redefinition: reading it would change or break elaboration.
    fs::write(
        dir.join("stale.v"),
        "module design; endmodule\nmodule rt_server(inout wire uplink, extra); endmodule\n",
    )
    .unwrap();
    fs::write(dir.join("lib/zz_stale.vh"), "`define RT_LENGTH 1\n").unwrap();
    fs::write(
        dir.join("design.materialized.yaml"),
        "kind: materialized\nversion: '1'\ncables: []\n",
    )
    .unwrap();
    fs::write(
        dir.join("extra.tcl"),
        "set_property RT_PHYSICAL_PORT nic9 [get_pins {hosts[0]/server/uplink}]\n",
    )
    .unwrap();
}

fn compile(dir: &Path) -> crate::phys::PhysicalTestBuild {
    crate::phys::build(&dir.join("design.v")).unwrap_or_else(|e| panic!("{}: {e:#}", dir.display()))
}

fn inputs(compiled: &crate::phys::PhysicalTestBuild, dir: &Path) -> BTreeSet<String> {
    let base = dir.canonicalize().unwrap();
    compiled
        .evidence()
        .inputs
        .iter()
        .map(|input| {
            // Captured inputs are published as project-relative labels (RT-ARCH-337,
            // RT-ARCH-343); resolve them against the project directory, never the
            // process working directory.
            assert!(
                input.path.is_relative(),
                "captured input label must be project-relative: {}",
                input.path.display()
            );
            base.join(&input.path)
                .canonicalize()
                .unwrap()
                .strip_prefix(&base)
                .unwrap_or_else(|_| panic!("input outside the project: {}", input.path.display()))
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

fn rooted(fabric: &fabric_model::FabricDef, dir: &Path) -> Value {
    let text = serde_json::to_string(fabric).unwrap();
    let mut text = text.replace(&dir.canonicalize().unwrap().display().to_string(), "<root>");
    text = text.replace(&dir.display().to_string(), "<root>");
    serde_json::from_str(&text).unwrap()
}

#[test]
fn lowering_reads_exactly_the_declared_inputs() {
    let clean = tempfile::tempdir().unwrap();
    copy_project(clean.path());
    let baseline = compile(clean.path());
    let declared: BTreeSet<String> = [
        "constraints.tcl",
        "design.json",
        "design.v",
        "lib/fabric.v",
        "lib/leaf_spine.v",
        "spec.json",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(inputs(&baseline, clean.path()), declared);

    let decoyed = tempfile::tempdir().unwrap();
    copy_project(decoyed.path());
    plant_decoys(decoyed.path());
    let with_decoys = compile(decoyed.path());
    assert_eq!(
        inputs(&with_decoys, decoyed.path()),
        declared,
        "undeclared neighbours are never inputs"
    );
    // Source origins record absolute document paths; normalize only the project
    // root so every other byte, including document digests, must match.
    let (a, b) = (
        rooted(&with_decoys.fabric, decoyed.path()),
        rooted(&baseline.fabric, clean.path()),
    );
    let differing: Vec<_> = a
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, v)| b.get(k.as_str()) != Some(*v))
        .map(|(k, v)| format!("{k}: {} vs {}", v, b[k.as_str()]))
        .collect();
    assert!(
        differing.is_empty(),
        "undeclared neighbours changed the model: {differing:?}"
    );
    assert_eq!(
        serde_json::to_value(&with_decoys.constraints().obligations).unwrap(),
        serde_json::to_value(&baseline.constraints().obligations).unwrap()
    );

    // A declared input does change the model: the oracle is not vacuous.
    let edited = tempfile::tempdir().unwrap();
    copy_project(edited.path());
    let design = edited.path().join("design.v");
    let text = fs::read_to_string(&design).unwrap();
    fs::write(&design, text.replace("LENGTH_MM(8000)", "LENGTH_MM(9000)")).unwrap();
    let changed = compile(edited.path());
    assert_ne!(
        rooted(&changed.fabric, edited.path()),
        rooted(&baseline.fabric, clean.path())
    );
    assert!(changed
        .fabric
        .connections
        .iter()
        .any(|c| c.length_nm.unwrap().nm() == 9000000000));
}

/// An input the manifest does not declare is rejected, not silently read.
#[test]
fn undeclared_include_is_rejected_not_read() {
    let dir = tempfile::tempdir().unwrap();
    copy_project(dir.path());
    plant_decoys(dir.path());
    let design = dir.path().join("design.v");
    let text = fs::read_to_string(&design).unwrap();
    fs::write(&design, format!("`include \"../outside.vh\"\n{text}")).unwrap();
    fs::write(
        dir.path().parent().unwrap().join("outside.vh"),
        "// undeclared\n",
    )
    .ok();
    let error = match crate::phys::build(&design) {
        Ok(_) => panic!("an undeclared include was read"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("undeclared") || error.contains("include"),
        "{error}"
    );
}

#[test]
fn fabric_def_identity_v1_parses_and_any_other_schema_is_rejected() {
    let digest = "a".repeat(64);
    let identity = format!("computwin.fabric-def-digest.v1:sha256:{digest}");
    assert!(identity.parse::<fabric_trust::FabricDefIdentity>().is_ok());
    for tag in [
        "computwin.fabric-def-digest.v2",
        "computwin.fabric-def-digest.v0",
        "computwin.fabric-def.v1",
        "racktwin.fabric-def.v1",
        "",
    ] {
        let other = format!("{tag}:sha256:{digest}");
        assert!(
            other.parse::<fabric_trust::FabricDefIdentity>().is_err(),
            "{tag}"
        );
    }
}

/// tests/fixtures/verilog/lane-trace-direct with every Mpo8 connector, face
/// and cable rewritten as `connector` with `positions` positions.
fn lane_trace_direct_as(dir: &Path, connector: &str, positions: u32) {
    let source = root().join("tests/fixtures/verilog/lane-trace-direct");
    for entry in fs::read_dir(&source).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    let path = dir.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    fn rewrite(value: &mut Value, connector: &str, positions: u32) {
        match value {
            Value::Object(map) => {
                if map.get("connector").and_then(Value::as_str) == Some("Mpo8") {
                    map.insert("connector".into(), Value::from(connector));
                }
                for key in ["positions", "fiber_strands"] {
                    if map.get(key).and_then(|v| v["literal"].as_u64()) == Some(8) {
                        map.insert(key.into(), serde_json::json!({"literal": positions}));
                    }
                }
                map.values_mut()
                    .for_each(|value| rewrite(value, connector, positions));
            }
            Value::Array(items) => items
                .iter_mut()
                .for_each(|value| rewrite(value, connector, positions)),
            _ => {}
        }
    }
    rewrite(&mut specs, connector, positions);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
}

/// RT-ARCH-766 F1: a lane-grouped MPO-12 cable carries one active Tx/Rx pair
/// (two strands) per lane. Its four unused positions belong to no lane, so
/// lowering, reload and route validation all count two strands per lane.
#[test]
fn mpo12_four_lane_cable_lowers_two_strands_per_lane() {
    let dir = tempfile::tempdir().unwrap();
    lane_trace_direct_as(dir.path(), "Mpo12", 12);
    let model = compile(dir.path());
    let lane_connections: Vec<_> = model
        .fabric
        .connections
        .iter()
        .filter(|c| !c.segment_cable_ids.is_empty())
        .collect();
    assert!(!lane_connections.is_empty());
    for connection in &lane_connections {
        assert_eq!(connection.positions, 2, "{connection:?}");
    }
    assert!(model
        .fabric
        .connectors
        .iter()
        .any(|c| c.connector_type == "Mpo12"));
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{error}"));
    model.assert_round_trip();
}

/// tests/fixtures/verilog/direct with every LcDuplex spelling replaced by
/// `connector` and the cable rewritten to `positions` positions of `medium`.
/// A copper cable carries no fiber strand count.
fn direct_as(dir: &Path, connector: &str, positions: u64, medium: &str) {
    let source = root().join("tests/fixtures/verilog/direct");
    for file in ["design.json", "design.v", "devices.json"] {
        fs::copy(source.join(file), dir.join(file)).unwrap();
    }
    let path = dir.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    fn rewrite(value: &mut Value, connector: &str) {
        match value {
            Value::Object(map) => {
                if map.get("connector").and_then(Value::as_str) == Some("LcDuplex") {
                    map.insert("connector".into(), Value::from(connector));
                }
                map.values_mut().for_each(|value| rewrite(value, connector));
            }
            Value::Array(items) => items.iter_mut().for_each(|value| rewrite(value, connector)),
            _ => {}
        }
    }
    rewrite(&mut specs, connector);
    for component in specs["components"].as_array_mut().unwrap() {
        if let Some(cable) = component.get_mut("cable") {
            cable["medium"] = Value::from(medium);
            cable["positions"] = serde_json::json!({ "literal": positions });
            if medium == "copper" {
                cable.as_object_mut().unwrap().remove("fiber_strands");
            } else {
                cable["fiber_strands"] = serde_json::json!({ "literal": positions });
            }
        }
    }
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
}

fn lowering_error(dir: &Path) -> String {
    match crate::phys::build(&dir.join("design.v")) {
        Ok(_) => panic!("{} lowered", dir.display()),
        Err(error) => format!("{error:#}"),
    }
}

/// RT-ARCH-766 F3a: a QSFP DAC is a two-ended copper cable with the sourced
/// electrical contact profile (8 positions, 4 active pairs) on both ends.
/// It lowers in connector mode, validates its routes, materializes with the
/// catalog capacity, and survives the persisted round trip byte for byte.
fn assert_dac_lowers(connector: &str, positions: u64) -> crate::phys::PhysicalTestBuild {
    let dir = tempfile::tempdir().unwrap();
    direct_as(dir.path(), connector, positions, "copper");
    let model = compile(dir.path());
    assert!(!model.fabric.connectors.is_empty());
    for authored in &model.fabric.connectors {
        assert_eq!(authored.connector_type, connector, "{authored:?}");
    }
    assert!(!model.fabric.connections.is_empty());
    for connection in &model.fabric.connections {
        assert_eq!(connection.medium.to_string(), "copper", "{connection:?}");
        assert_eq!(u64::from(connection.positions), positions, "{connection:?}");
    }
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{connector}: {error}"));
    model
}

#[test]
fn native_copper_dac_external_cable_lowers() {
    let model = assert_dac_lowers("Qsfp", 8);
    let materialized =
        fabric_engine::materialization::materialize(&model.fabric, Default::default())
            .unwrap_or_else(|error| panic!("{error:#}"));
    assert!(!materialized.connectors.is_empty());
    for connector in &materialized.connectors {
        assert_eq!(connector.capacity, 8, "{connector:?}");
    }
    model.assert_round_trip();
    let copy = model.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let changed = db
            .execute(
                "UPDATE component_specification SET value = replace(value, '\"copper\"', '\"fiber\"') WHERE value LIKE '%\"copper\"%'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
}

/// RT-ARCH-766 O1 (planned default): a copper cable with an optical shell
/// (copper LcDuplex, as the progression fixtures and the XIAO stand-ins use)
/// stays accepted. It lowers as copper, validates its routes and survives the
/// persisted round trip byte for byte; a reopened medium flip is refused.
#[test]
fn copper_lc_duplex_cable_lowers_and_round_trips() {
    let model = assert_dac_lowers("LcDuplex", 2);
    let (_stored, reopened) = model.reopen().unwrap_or_else(|error| panic!("{error:#}"));
    assert!(reopened
        .fabric
        .connections
        .iter()
        .all(|c| c.medium.to_string() == "copper"));
    model.assert_round_trip();
    let copy = model.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let changed = db
            .execute(
                "UPDATE component_specification SET value = replace(value, '\"copper\"', '\"fiber\"') WHERE value LIKE '%\"copper\"%'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
}

#[test]
fn osfp_and_sfp_dacs_lower_with_catalog_positions() {
    assert_dac_lowers("Osfp", 16);
    assert_dac_lowers("Sfp", 2);
}

/// RT-ARCH-766 F11: a position-only spelling has no catalog profile, so it
/// is rejected once at lowering, pointing to RT-ARCH-740, instead of lowering
/// and failing the mate-key and route checks downstream.
#[test]
fn custom_connector_spellings_are_rejected_at_lowering() {
    for (spelling, positions) in [("custom2", 2), ("custom3", 3)] {
        let dir = tempfile::tempdir().unwrap();
        direct_as(dir.path(), spelling, positions, "fiber");
        let message = lowering_error(dir.path());
        assert!(message.contains("cable/"), "{message}");
        assert!(message.contains(&format!("'{spelling}'")), "{message}");
        assert!(message.contains("RT-ARCH-740"), "{message}");
        assert!(
            !message.contains("expected a supplied connector catalog key"),
            "{message}"
        );
    }
}

/// RT-ARCH-766 F11: an alias of a catalog profile is rejected with the exact
/// key to write; the key itself still lowers.
#[test]
fn alias_connector_spelling_is_rejected_naming_the_catalog_key() {
    for alias in ["LC", "lc_duplex"] {
        let dir = tempfile::tempdir().unwrap();
        direct_as(dir.path(), alias, 2, "fiber");
        let message = lowering_error(dir.path());
        assert!(message.contains("cable/"), "{message}");
        assert!(message.contains(&format!("'{alias}'")), "{message}");
        assert!(message.contains("'LcDuplex'"), "{message}");
    }
    let dir = tempfile::tempdir().unwrap();
    direct_as(dir.path(), "LcDuplex", 2, "fiber");
    compile(dir.path());
}

#[test]
fn dac_positions_must_match_electrical_profile() {
    let dir = tempfile::tempdir().unwrap();
    direct_as(dir.path(), "Osfp", 8, "copper");
    let message = lowering_error(dir.path());
    assert!(
        message.contains("disagrees with connector capacity 16"),
        "{message}"
    );
}

#[test]
fn fiber_cable_with_electrical_connector_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    direct_as(dir.path(), "Qsfp", 8, "fiber");
    let message = lowering_error(dir.path());
    assert!(message.contains("electrical connector"), "{message}");
}

/// RT-ARCH-1004 (RT-ARCH-766 O5): a bare QSFP cage (no installed transceiver) has its per-lane
/// evidence in the sourced contact table (lane `l` is active pair `l`) and in the device's lane
/// groups, so multi-lane copper between bare cages is one two-ended cable with one link per lane.
#[test]
fn multi_lane_direct_copper_between_bare_cages_is_one_link_per_lane() {
    let dir = tempfile::tempdir().unwrap();
    lane_trace_direct_as(dir.path(), "Qsfp", 8);
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        let object = component.as_object_mut().unwrap();
        object.remove("transceivers");
        for partition in object
            .get_mut("port_capacity_partitions")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            partition["form_factor"] = Value::from("QSFP");
        }
        if let Some(cable) = object.get_mut("cable") {
            cable["medium"] = Value::from("copper");
            cable.as_object_mut().unwrap().remove("fiber_strands");
        }
    }
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let model = compile(dir.path());
    let lane_connections: Vec<_> = model
        .fabric
        .connections
        .iter()
        .filter(|c| !c.segment_cable_ids.is_empty())
        .collect();
    // One link per lane: the active pairs of the sourced cage (eight positions, four pairs) and
    // two strands each.
    let pairs = fabric_model::electrical_contacts::electrical_connector("Qsfp")
        .unwrap()
        .profile()
        .active_pairs
        .len();
    assert_eq!(lane_connections.len(), pairs * 2, "{lane_connections:?}");
    assert!(lane_connections
        .iter()
        .all(|c| usize::from(c.positions) == 8 / pairs));
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{error}"));
}

/// tests/fixtures/verilog/lane-trace-direct copied into `dir` with `ltd_leaf`
/// as a composite switch: it instantiates an `ltd.asic.v1` network_asic on
/// `p`, and every `ltd.leaf.v1` terminal exports `asic/p[i]`. `leaf_connector`
/// and `asic_connector` set (or, as `None`, omit) each side's connector.
fn composite_lane_trace(dir: &Path, leaf_connector: Option<&str>, asic_connector: Option<&str>) {
    let source = root().join("tests/fixtures/verilog/lane-trace-direct");
    for file in ["design.json", "constraints.tcl", "devices.json"] {
        fs::copy(source.join(file), dir.join(file)).unwrap();
    }
    let hdl = fs::read_to_string(source.join("design.v")).unwrap();
    let blackbox =
        "(* blackbox, rt_spec=\"ltd.leaf.v1\" *) module ltd_leaf(inout wire [7:0] p); endmodule";
    assert!(hdl.contains(blackbox));
    fs::write(
        dir.join("design.v"),
        hdl.replace(
            blackbox,
            "(* blackbox, rt_spec=\"ltd.asic.v1\" *) module ltd_asic(inout wire [7:0] p); endmodule\n\
             (* rt_spec=\"ltd.leaf.v1\" *) module ltd_leaf(inout wire [7:0] p); ltd_asic asic(.p(p)); endmodule",
        ),
    )
    .unwrap();
    let path = dir.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let leaf = components
        .iter_mut()
        .find(|c| c["id"] == "ltd.leaf.v1")
        .unwrap();
    let modes = leaf["modes"].clone();
    for (bit, terminal) in leaf["terminals"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        terminal["export"] =
            serde_json::json!({"instance": ["asic"], "interface": "p", "bit": bit});
        match leaf_connector {
            Some(connector) => terminal["connector"] = Value::from(connector),
            None => {
                terminal.as_object_mut().unwrap().remove("connector");
            }
        }
    }
    let ids: Vec<String> = (0..8).map(|i| format!("p{i}")).collect();
    let mut asic = serde_json::json!({
        "id": "ltd.asic.v1", "revision": "1", "kind": "network_asic",
        "source": {"title": "Illustrative native viewer test fixture; no vendor facts", "reference": "fixture", "revision": "1"},
        "interfaces": {"p": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ids}}},
        "terminals": ids.iter().enumerate().map(|(index, id)| serde_json::json!({
            "id": id, "logical_index": index, "modes": ["ethernet"]
        })).collect::<Vec<_>>(),
        "modes": modes,
        "facts": {}
    });
    if let Some(connector) = asic_connector {
        for terminal in asic["terminals"].as_array_mut().unwrap() {
            terminal["connector"] = Value::from(connector);
        }
    }
    components.push(asic);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
}

fn connector_binds(fabric: &fabric_model::FabricDef) -> Vec<(String, Option<String>)> {
    fabric
        .connectors
        .iter()
        .map(|c| (c.connector_type.clone(), c.bind_port.clone()))
        .collect()
}

/// RT-ARCH-766 F13 (RT-ARCH-741 inner-chip box 2): a two-ended lane cable on
/// a switch that exports its terminals from an inner network ASIC finds its
/// lane face on the switch, not on the chip, and lowers exactly like the
/// shipped blackbox switch.
#[test]
fn lane_cable_finds_its_face_on_the_exporting_switch() {
    let dir = tempfile::tempdir().unwrap();
    composite_lane_trace(dir.path(), Some("Mpo8"), Some("Mpo8"));
    let model = compile(dir.path());
    let shipped = compile(&root().join("tests/fixtures/verilog/lane-trace-direct")).fabric;
    assert_eq!(model.fabric.connections, shipped.connections);
    assert_eq!(connector_binds(&model.fabric), connector_binds(&shipped));
    assert!(connector_binds(&model.fabric)
        .iter()
        .any(|(_, port)| port.as_deref() == Some("RACK/leaf/p4")));
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{error}"));
}

/// tests/fixtures/verilog/direct copied into `dir` with each `example.server.v1`
/// a composite computer: `nic0` exports an inner `example.nic.v1`
/// nic_controller. `server_connector` and `nic_connector` set (or, as `None`,
/// omit) each side's connector.
fn composite_direct(dir: &Path, server_connector: Option<&str>, nic_connector: Option<&str>) {
    let source = root().join("tests/fixtures/verilog/direct");
    for file in ["design.json", "devices.json"] {
        fs::copy(source.join(file), dir.join(file)).unwrap();
    }
    let hdl = fs::read_to_string(source.join("design.v")).unwrap();
    let blackbox = "(* blackbox, rt_spec = \"example.server.v1\" *)\nmodule server(inout wire uplink); endmodule";
    assert!(hdl.contains(blackbox));
    fs::write(
        dir.join("design.v"),
        hdl.replace(
            blackbox,
            "(* blackbox, rt_spec = \"example.nic.v1\" *) module nic(inout wire port); endmodule\n\
             (* rt_spec = \"example.server.v1\" *) module server(inout wire uplink); nic controller(.port(uplink)); endmodule",
        ),
    )
    .unwrap();
    let path = dir.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let server = components
        .iter_mut()
        .find(|c| c["id"] == "example.server.v1")
        .unwrap();
    let modes = server["modes"].clone();
    let terminal = &mut server["terminals"][0];
    terminal["export"] =
        serde_json::json!({"instance": ["controller"], "interface": "port", "bit": 0});
    match server_connector {
        Some(connector) => terminal["connector"] = Value::from(connector),
        None => {
            terminal.as_object_mut().unwrap().remove("connector");
        }
    }
    let mut nic = serde_json::json!({
        "id": "example.nic.v1", "revision": "1", "kind": "nic_controller",
        "source": {"title": "Illustrative test fixture; no vendor facts", "reference": "fixture", "revision": "1"},
        "interfaces": {"port": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["p0"]}}},
        "terminals": [{"id": "p0", "logical_index": 0, "modes": ["eth100"]}],
        "modes": modes,
        "facts": {}
    });
    if let Some(connector) = nic_connector {
        nic["terminals"][0]["connector"] = Value::from(connector);
    }
    components.push(nic);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
}

/// RT-ARCH-766 F13 guard: a device terminal may omit its connector today
/// when the chip declares it; the cable then checks the chip's connector.
#[test]
fn exported_terminal_without_device_connector_keeps_the_chip_connector() {
    let control = compile(&root().join("tests/fixtures/verilog/direct"));
    let dir = tempfile::tempdir().unwrap();
    composite_direct(dir.path(), None, Some("LcDuplex"));
    let model = compile(dir.path());
    assert_eq!(model.fabric.connections, control.fabric.connections);
    assert_eq!(
        connector_binds(&model.fabric),
        connector_binds(&control.fabric)
    );
}

/// RT-ARCH-766 F13 (RT-ARCH-741 inner-chip box 3): a chip terminal may omit
/// the connector its exporting device declares; the cable mates the device's.
#[test]
fn chip_terminal_may_omit_the_exporting_device_connector() {
    let dir = tempfile::tempdir().unwrap();
    composite_lane_trace(dir.path(), Some("Mpo8"), None);
    let model = compile(dir.path());
    let shipped = compile(&root().join("tests/fixtures/verilog/lane-trace-direct")).fabric;
    assert_eq!(model.fabric.connections, shipped.connections);
    assert_eq!(connector_binds(&model.fabric), connector_binds(&shipped));
}

/// RT-ARCH-766 F13: when both an exporting terminal and its chip terminal
/// declare a connector they must agree, and the error names both.
#[test]
fn export_connector_disagreement_names_both_terminals() {
    let dir = tempfile::tempdir().unwrap();
    composite_lane_trace(dir.path(), Some("Mpo8"), Some("LcDuplex"));
    let message = lowering_error(dir.path());
    for part in ["RACK/leaf/p0", "RACK/leaf/asic/p0", "Mpo8", "LcDuplex"] {
        assert!(message.contains(part), "{part}: {message}");
    }
}

/// RT-ARCH-766 F13 (RT-ARCH-741 inner-chip box 4): a lane group on a chip names the owners that
/// take lane groups and points to the exporting computer or switch, naming it for a chip inside
/// one. A rack declares no terminals, so it is refused before it can carry a lane group.
#[test]
fn lane_group_on_a_rack_or_chip_names_owners_and_the_exporting_device() {
    let lane_group = |component: &mut Value| {
        let ids: Vec<String> = (0..4).map(|i| format!("g{i}")).collect();
        let terminals = component
            .as_object_mut()
            .unwrap()
            .entry("terminals")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .unwrap();
        if terminals.is_empty() {
            for id in &ids {
                terminals.push(serde_json::json!({"id": id, "modes": ["ethernet"]}));
            }
        }
        // Four-lane groups, as an Mpo8 face carries.
        let mut groups = Vec::new();
        for (index, chunk) in terminals.chunks_mut(4).enumerate() {
            let group = format!("g{index}");
            let ids: Vec<String> = chunk
                .iter_mut()
                .map(|terminal| {
                    terminal["lane_group"] = Value::from(group.as_str());
                    terminal["id"].as_str().unwrap().to_owned()
                })
                .collect();
            groups.push(serde_json::json!({"id": group, "terminals": ids}));
        }
        component["lane_groups"] = Value::Array(groups);
        if let Some(interface) = component.pointer_mut("/interfaces/p") {
            interface["granularity"] = Value::from("lane");
        }
    };
    for (owner, device) in [("ltd.rack.v1", None), ("ltd.asic.v1", Some("RACK/leaf"))] {
        let dir = tempfile::tempdir().unwrap();
        composite_lane_trace(dir.path(), Some("Mpo8"), Some("Mpo8"));
        let path = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let component = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == owner)
            .unwrap();
        lane_group(component);
        fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
        let message = lowering_error(dir.path());
        if device.is_none() {
            // A rack declares no terminals at all, so no lane group can be written on it.
            assert!(
                message.contains("a rack declares no terminals"),
                "{owner}: {message}"
            );
            continue;
        }
        for part in [
            "computers, switches, panels, two-ended cables and harnesses",
            "exporting computer or switch",
        ] {
            assert!(message.contains(part), "{owner}: {part}: {message}");
        }
        if let Some(device) = device {
            assert!(
                message.contains(&format!("({device})")),
                "{owner}: {message}"
            );
        }
    }
}

#[test]
fn source_inspection_shares_each_complete_device_binding() {
    use fabric_engine::{model_store::physical, verilog_persistence};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    let design = root().join("examples/designs/rack-to-chip-illustrative-gpu/design.v");
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(&design, archive.path(), Default::default(), false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    assert_eq!(tables.components.len(), 1057);
    assert_eq!(tables.component_bindings.len(), 26);
    let mut by_id = BTreeMap::new();
    for id in tables.component_bindings.keys() {
        by_id.insert(
            id.clone(),
            Arc::new(
                verilog_persistence::bound_from_tables(
                    &tables.component_specifications,
                    &tables.component_bindings,
                    id,
                )
                .unwrap(),
            ),
        );
    }
    let read: BTreeMap<_, _> = tables
        .components
        .iter()
        .map(|(path, id)| (path.clone(), Arc::clone(&by_id[id])))
        .collect();
    assert_eq!(read.len(), 1057);
    let expected = verilog_persistence::component_values(&read).unwrap();
    assert_eq!(
        serde_json::to_value(&tables.component_bindings).unwrap(),
        expected.bindings
    );
    assert_eq!(
        serde_json::to_value(&tables.component_specifications).unwrap(),
        expected.specifications
    );
    let mut allocations = BTreeSet::new();
    for bound in read.values() {
        allocations.insert(Arc::as_ptr(bound));
    }
    assert_eq!(
        allocations.len(),
        26,
        "one immutable value per complete binding"
    );
}
