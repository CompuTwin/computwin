#![cfg(feature = "verilog")]
//! Only explicitly constrained nets require the temporary constraint-cable projection.
use std::path::Path;

fn fixture() -> tempfile::TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let directory = tempfile::tempdir().unwrap();
    for name in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(name), directory.path().join(name)).unwrap();
    }
    let path = directory.path().join("design.v");
    let text = std::fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "module design;\n    wire diagnostic_zero = 1'b0;",
    );
    std::fs::write(path, text).unwrap();
    directory
}

#[test]
fn unused_constant_net_is_not_a_physical_attachment() {
    let directory = fixture();
    let model = crate::phys::build(&directory.path().join("design.v"))
        .expect("an unused ordinary constant declaration must not become physical wiring");
    assert_eq!(model.fabric.connections.len(), 1);
    let connection = &model.fabric.connections[0];
    assert_eq!(connection.src_path, "left/nic0");
    assert_eq!(connection.dst_path, "right/nic0");
    assert_eq!(connection.segment_cable_ids, ["cable"]);
    assert_eq!(model.link_configurations().len(), 1);
}

#[test]
fn constant_on_physical_terminal_still_rejects() {
    let directory = fixture();
    let path = directory.path().join("design.v");
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace(".uplink(left_end)", ".uplink(diagnostic_zero)");
    std::fs::write(&path, text).unwrap();
    let error = match crate::phys::build(&path) {
        Ok(_) => panic!("constant on physical terminal must reject"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("constant")
            || format!("{error:#}").contains("net has no realized physical cable"),
        "{error:#}"
    );
}

#[test]
fn explicitly_constrained_constant_net_still_rejects() {
    let directory = fixture();
    let path = directory.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(&path, manifest.to_string()).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_MAX_LENGTH_MM 1000 [get_nets diagnostic_zero]\n",
    )
    .unwrap();
    let error = match crate::phys::build(&directory.path().join("design.v")) {
        Ok(_) => panic!("constrained constant net must reject"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("constant")
            || format!("{error:#}").contains("net has no realized physical cable"),
        "{error:#}"
    );
}

#[test]
fn saved_model_identifies_the_cables_on_each_constrained_net() {
    use fabric_engine::{model_store, term_graph::Val};
    use fabric_model::optical::ConstraintMode;

    let directory = fixture();
    let path = directory.path().join("design.v");
    let text = std::fs::read_to_string(&path).unwrap().replace(
        "wire left_end, right_end;",
        "wire left_end, right_end; wire [9:8] bus; assign bus[9] = left_end; assign bus[8] = right_end;",
    );
    let pair = text.replace("module design;", "module pair;");
    std::fs::write(
        &path,
        format!("{pair}\nmodule design; pair a(); pair b(); endmodule\n"),
    )
    .unwrap();
    let manifest_path = directory.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "create_network_domain a\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/left/uplink] {*}[get_pins a/right/uplink]] [get_domains a]\n\
         create_network_domain b\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins b/left/uplink] {*}[get_pins b/right/uplink]] [get_domains b]\n\
         set_property RT_MAX_LENGTH_MM 100000 [get_nets a/left_end]\n\
         set_property RT_MAX_LENGTH_MM 100000 [get_nets b/left_end]\n\
         set_property RT_MAX_LENGTH_MM 100000 [get_nets {a/bus[9]}]\n",
    )
    .unwrap();
    let expected = serde_json::json!({
        "a/left_end": ["a/cable"],
        "b/left_end": ["b/cable"],
        "a/bus[9]": ["a/cable"]
    });
    let archive = tempfile::tempdir().unwrap();
    let built =
        model_store::physical::build_archive(&path, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &path,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built.seal,
    )
    .unwrap();
    assert_eq!(built.seal.sha256, replay_seal.sha256);
    directory.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let bindings: Vec<_> = saved
        .graph
        .rows("term_fact")
        .iter()
        .filter(|row| row[1] == Val::text("constrained_net_bindings"))
        .collect();
    assert_eq!(bindings.len(), 1, "both placements share their wire names");
    let Val::Text(json) = &bindings[0][2] else {
        panic!("expected term bindings")
    };
    let aliases: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(aliases.as_object().unwrap().len(), 2);
    assert_eq!(aliases["left_end"], aliases["bus[9]"]);
    let actual =
        fabric_engine::term_graph::producer_fact(&saved, "constrained_net_cables").unwrap();
    assert_eq!(actual, Some(expected));
}

#[test]
fn referenced_bus_alias_preserves_cable_constraints_without_realizing_unused_constants() {
    let directory = fixture();
    let path = directory.path().join("design.v");
    let text = std::fs::read_to_string(&path).unwrap().replace(
        "wire left_end, right_end;",
        "wire left_end, right_end;\n    wire [9:8] bus;\n    assign bus[9] = left_end;\n    assign bus[8] = right_end;",
    );
    std::fs::write(&path, text).unwrap();
    let manifest_path = directory.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(manifest_path, manifest.to_string()).unwrap();
    std::fs::write(directory.path().join("constraints.tcl"),
        "set_property RT_MAX_LENGTH_MM 100000 [get_nets {bus[9]}]\nset_property RT_MAX_LENGTH_MM 100000 [get_nets bus]\n").unwrap();
    let model = crate::phys::build(&path).unwrap();
    assert_eq!(model.fabric.connections.len(), 1);
    assert_eq!(model.fabric.connections[0].segment_cable_ids, ["cable"]);
    assert_eq!(model.constraints().obligations.len(), 2);
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_MAX_LENGTH_MM 1 [get_nets {bus[9]}]\n",
    )
    .unwrap();
    let error = match crate::phys::build(&path) {
        Ok(_) => panic!("short RT_MAX_LENGTH_MM must reject"),
        Err(error) => error,
    };
    assert!(matches!(
        error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
        Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
    ));
    assert!(
        format!("{error:#}").contains("RT_MAX_LENGTH_MM"),
        "{error:#}"
    );
}
