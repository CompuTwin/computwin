#![cfg(feature = "verilog")]
use serde_json::{json, Value};

fn fixture() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(file), directory.path().join(file)).unwrap();
    }
    directory
}
fn specs(directory: &tempfile::TempDir) -> Value {
    serde_json::from_slice(&std::fs::read(directory.path().join("devices.json")).unwrap()).unwrap()
}
fn save(directory: &tempfile::TempDir, value: &Value) {
    let text = serde_json::to_string(value).unwrap();
    // A malformed specification is a broken review fixture, not rejection evidence.
    fabric_verilog::specification::SpecificationRegistry::from_json(&text).unwrap();
    std::fs::write(directory.path().join("devices.json"), text).unwrap();
}
fn exported_server(cable_rate: u64) -> tempfile::TempDir {
    let directory = fixture();
    let mut value = specs(&directory);
    let mut nic = value["components"][0].clone();
    nic["id"] = json!("example.nic.v1");
    nic["kind"] = json!("nic_controller");
    let mut faster = nic["modes"][0].clone();
    faster["id"] = json!("eth200");
    faster["rate_bps"]["literal"] = json!(200_000_000_000_u64);
    nic["modes"].as_array_mut().unwrap().push(faster);
    nic["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
    value["components"].as_array_mut().unwrap().push(nic);
    value["components"][0]["terminals"][0]["export"] = json!({
        "instance": ["nic"], "interface": "uplink", "bit": 0
    });
    value["components"][1]["modes"][0]["rate_bps"]["literal"] = json!(cable_rate);
    save(&directory, &value);
    let path = directory.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap().replace(
        "(* blackbox, rt_spec = \"example.server.v1\" *)\nmodule server(inout wire uplink); endmodule",
        "(* blackbox, rt_spec = \"example.nic.v1\" *)\nmodule nic(inout wire uplink); endmodule\n(* rt_spec = \"example.server.v1\" *)\nmodule server(inout wire uplink); nic nic(.uplink(uplink)); endmodule"
    );
    std::fs::write(path, source).unwrap();
    directory
}
fn rack_with_cable(allow_cable: bool) -> tempfile::TempDir {
    let directory = fixture();
    let mut value = specs(&directory);
    value["components"].as_array_mut().unwrap().push(json!({
        "id": "example.rack.v1", "revision": "1", "kind": "rack",
        "source": {"title": "Review rack", "reference": "fixture", "revision": "1"},
        "containment": {"allowed_children": if allow_cable {vec!["computer", "cable"]} else {vec!["computer"]}},
        "facts": {"rack_units": {"value": {"literal": 42}, "unit": "rack_units"}}
    }));
    value["components"][1]["containment"] = json!({
        "allowed_parents": if allow_cable {vec!["rack"]} else {vec!["computer"]}
    });
    save(&directory, &value);
    let path = directory.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "(* rt_spec = \"example.rack.v1\" *) module rack_assembly;",
    );
    std::fs::write(
        path,
        format!("{source}\nmodule design; rack_assembly rack(); endmodule\n"),
    )
    .unwrap();
    directory
}

fn exported_internal_link(rate: u64) -> tempfile::TempDir {
    let directory = exported_server(rate);
    let mut value = specs(&directory);
    value["components"][0]["kind"] = json!("nic_controller");
    value["components"][1]["kind"] = json!("internal_link");
    value["components"][1]
        .as_object_mut()
        .unwrap()
        .remove("cable");
    value["components"][1]["internal_link"] = json!({
        "topology": "point_to_point", "protocol": "ethernet", "mode": "eth100", "bidirectional": true
    });
    value["components"].as_array_mut().unwrap().push(json!({
        "id": "example.host.v1", "revision": "1", "kind": "computer",
        "source": {"title": "Review host", "reference": "fixture", "revision": "1"}
    }));
    save(&directory, &value);
    let path = directory.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "(* rt_spec = \"example.host.v1\" *) module host;",
    );
    std::fs::write(
        path,
        format!("{source}\nmodule design; host computer(); endmodule\n"),
    )
    .unwrap();
    directory
}

fn add_nested_export(directory: &tempfile::TempDir) {
    let mut value = specs(directory);
    let mut leaf = value["components"][2].clone();
    leaf["id"] = json!("example.leaf.v1");
    value["components"].as_array_mut().unwrap().push(leaf);
    value["components"][2]["terminals"][0]["export"] = json!({
        "instance": ["leaf"], "interface": "uplink", "bit": 0
    });
    save(directory, &value);
    let path = directory.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap().replace(
        "(* blackbox, rt_spec = \"example.nic.v1\" *)\nmodule nic(inout wire uplink); endmodule",
        "(* blackbox, rt_spec = \"example.leaf.v1\" *)\nmodule leaf(inout wire uplink); endmodule\n(* rt_spec = \"example.nic.v1\" *)\nmodule nic(inout wire uplink); leaf leaf(.uplink(uplink)); endmodule"
    );
    std::fs::write(path, source).unwrap();
}

#[test]
fn nested_exports_intersect_all_wrapper_modes_for_external_cables() {
    for rate in [100_000_000_000, 200_000_000_000] {
        let directory = exported_server(rate);
        add_nested_export(&directory);
        let result = crate::phys::build(&directory.path().join("design.v"));
        if rate == 100_000_000_000 {
            let compiled = result.unwrap();
            assert_eq!(compiled.link_configurations()["cable"].rate_bps, Some(rate));
            assert!(compiled.components.contains_key("left/nic/leaf"));
        } else {
            let error = format!(
                "{:#}",
                result.expect_err("a wider intermediate export cannot erase the outer restriction")
            );
            assert!(
                error.contains("no compatible physical protocol mode"),
                "{error}"
            );
        }
    }
}

#[test]
fn nested_exports_intersect_all_wrapper_modes_for_internal_links() {
    for rate in [100_000_000_000, 200_000_000_000] {
        let directory = exported_internal_link(rate);
        add_nested_export(&directory);
        let result = crate::phys::build(&directory.path().join("design.v"));
        if rate == 100_000_000_000 {
            let compiled = result.unwrap();
            assert!(compiled.components.contains_key("computer/left/nic/leaf"));
            assert!(compiled.fabric.internal_topology.is_some());
        } else {
            let error = format!(
                "{:#}",
                result.expect_err("internal links must honor every enclosing export restriction")
            );
            assert!(
                error.contains("incompatible internal protocol/lane mode"),
                "{error}"
            );
        }
    }
}

#[test]
fn internal_link_preserves_exported_wrapper_mode_limits() {
    let directory = exported_internal_link(200_000_000_000);
    if crate::phys::build(&directory.path().join("design.v")).is_ok() {
        panic!("accepted internal 200 Gbit/s link through wrapper declaring only 100 Gbit/s");
    }
}

#[test]
fn internal_link_accepts_mode_supported_by_wrapper_and_child() {
    let directory = exported_internal_link(100_000_000_000);
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    let internal = compiled.fabric.internal_topology.unwrap();
    let owner = internal
        .instances
        .iter()
        .find(|i| i.owner_path == "computer")
        .unwrap();
    assert!(owner
        .topology
        .links
        .iter()
        .any(|link| link.id == "cable/attachment/a"));
}

#[test]
fn exported_wrapper_mode_limits_cannot_be_broadened_by_child_aliases() {
    let directory = exported_server(200_000_000_000);
    let result = crate::phys::build(&directory.path().join("design.v"));
    if let Ok(compiled) = result {
        panic!(
            "accepted cable rate {:?} through a wrapper terminal declaring only 100 Gbit/s",
            compiled.link_configurations()["cable"].rate_bps
        );
    }
}
#[test]
fn exported_wrapper_accepts_a_mode_declared_by_wrapper_and_child() {
    let directory = exported_server(100_000_000_000);
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    assert_eq!(
        compiled.link_configurations()["cable"].rate_bps,
        Some(100_000_000_000)
    );
}
#[test]
fn cable_containment_must_satisfy_actual_parent_and_child_contracts() {
    let directory = rack_with_cable(false);
    let result = crate::phys::build(&directory.path().join("design.v"));
    let error = match result {
        Ok(compiled) => panic!("accepted {} cable under rack despite rack forbidding cable children and cable permitting only computer parents", compiled.components["rack/cable"].specification.id),
        Err(error) => format!("{error:#}"),
    };
    assert!(error.contains("cannot physically contain"), "{error}");
    assert!(error.contains("rack/cable"), "{error}");
}
#[test]
fn cable_containment_accepts_an_explicitly_permitted_rack_pair() {
    let directory = rack_with_cable(true);
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    assert_eq!(
        compiled.fabric.connections[0].cable_name.as_deref(),
        Some("rack/cable")
    );
}

#[test]
fn cable_containment_enforces_each_side_through_unbound_hdl_scopes() {
    for parent_forbids in [false, true] {
        let directory = rack_with_cable(true);
        let mut value = specs(&directory);
        if parent_forbids {
            value["components"][2]["containment"]["allowed_children"] = json!(["computer"]);
        } else {
            value["components"][1]["containment"]["allowed_parents"] = json!(["computer"]);
        }
        save(&directory, &value);
        let path = directory.path().join("design.v");
        let source = std::fs::read_to_string(&path).unwrap().replace(
            "(* rt_spec = \"example.rack.v1\" *) module rack_assembly;",
            "module contents;",
        );
        std::fs::write(path, format!("{source}\n(* rt_spec = \"example.rack.v1\" *) module rack_assembly; contents scope(); endmodule\n")).unwrap();
        let error = match crate::phys::build(&directory.path().join("design.v")) {
            Ok(_) => panic!("each containment contract must apply across an ordinary HDL scope"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains("cannot physically contain"), "{error}");
        assert!(error.contains("rack/scope/cable"), "{error}");
    }
}

#[test]
fn cable_containment_does_not_invent_a_physical_parent_at_top_level() {
    let directory = fixture();
    let mut value = specs(&directory);
    value["components"][1]["containment"] = json!({"allowed_parents": ["computer"]});
    save(&directory, &value);
    crate::phys::build(&directory.path().join("design.v")).unwrap();
}
