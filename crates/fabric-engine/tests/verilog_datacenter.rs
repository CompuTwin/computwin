#![cfg(feature = "verilog")]

//! Capability boundaries required by the advertised power-capped datacenter.
//! These tests do not claim the missing full datacenter project is implemented.
use serde_json::json;

fn direct_fixture() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(file), directory.path().join(file)).unwrap();
    }
    directory
}

#[test]
fn datacenter_capability_probe_has_a_valid_direct_native_control() {
    let directory = direct_fixture();
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    assert_eq!(compiled.fabric.computes.len(), 2);
    assert_eq!(compiled.fabric.connections.len(), 1);
    let connection = &compiled.fabric.connections[0];
    let mut ends = [connection.src_path.as_str(), connection.dst_path.as_str()];
    ends.sort();
    assert_eq!(ends, ["left/nic0", "right/nic0"]);
    assert_eq!(connection.cable_name.as_deref(), Some("cable"));
    assert_eq!(connection.length_nm.unwrap().nm(), 1000000000);
    assert_eq!(connection.positions, 2);
    assert_eq!(
        compiled.link_configurations()["cable"].rate_bps,
        Some(100_000_000_000)
    );
    assert_eq!(
        compiled.fabric.device_hardware_facts["left"].capacity_bytes,
        None
    );
}

#[test]
fn datacenter_panel_without_authored_continuity_fails_closed() {
    let directory = direct_fixture();
    let path = directory.path().join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    // Even an unpopulated panel must remain a physical object. This isolates
    // kind lowering from the separate missing terminal/feedthrough capability.
    specs["components"].as_array_mut().unwrap().push(json!({
        "id": "datacenter.panel-probe.v1", "revision": "1", "kind": "panel",
        "source": {
            "title": "Datacenter endpoint patch-panel envelope",
            "reference": "examples/hyperscale/ai_hyperscale_200mw_power_capped.intent.yaml",
            "revision": "1"
        },
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    }));
    let serialized = serde_json::to_string(&specs).unwrap();
    fabric_verilog::specification::SpecificationRegistry::from_json(&serialized).unwrap();
    std::fs::write(path, serialized).unwrap();
    let path = directory.path().join("design.v");
    let source = std::fs::read_to_string(&path)
        .unwrap()
        .replace("module design;", "module design; panel patch_panel();");
    std::fs::write(path, format!("{source}\n(* blackbox, rt_spec=\"datacenter.panel-probe.v1\" *) module panel; endmodule\n")).unwrap();
    let error = match crate::phys::build(&directory.path().join("design.v")) {
        Ok(_) => panic!("an unsupported physical panel must not silently disappear"),
        Err(error) => error,
    };
    let diagnostic = format!("{error:#}");
    assert!(
        diagnostic
            .contains("physical panel requires explicit front/back terminals and passive wiring"),
        "{diagnostic}"
    );
    assert!(error
        .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
        .is_none());
}
