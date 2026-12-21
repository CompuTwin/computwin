#![cfg(feature = "verilog")]
//! RT-ARCH-121: device substitution uses ordinary conditional generate over an explicit
//! integer profile parameter. Compatible substitutes lower with their own specification
//! identity; incompatible interfaces reject; a module-type parameter is not invented.
use serde_json::{json, Value};
use std::fs;

const DESIGN: &str = r#"
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.server_dual_rate.v1" *)
module server_dual_rate(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.server_ib.v1" *)
module server_ib(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.server_wide.v1" *)
module server_wide(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design #(parameter SERVER_PROFILE = 0);
    wire left_end, right_end;
    server left(.uplink(left_end));
    generate if (SERVER_PROFILE == 0) begin: baseline
        server right(.uplink(right_end));
    end else if (SERVER_PROFILE == 1) begin: dual_rate
        server_dual_rate right(.uplink(right_end));
    end else if (SERVER_PROFILE == 2) begin: infiniband
        server_ib right(.uplink(right_end));
    end else begin: wide
        server_wide right(.uplink(right_end));
    end endgenerate
    fiber cable(.a(left_end), .b(right_end));
endmodule
"#;

fn project(profile: i64, source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    fs::copy(fixture.join("design.json"), dir.path().join("design.json")).unwrap();
    fs::write(dir.path().join("design.v"), source).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(dir.path().join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = json!({ "SERVER_PROFILE": profile });
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let server = components[0].clone();
    // Compatible substitute: another identity that also supports the cable's 100G mode.
    let mut dual = server.clone();
    dual["id"] = json!("example.server_dual_rate.v1");
    dual["modes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"eth25","protocol":"ethernet","rate_bps":{"literal":25000000000_u64},"lanes":{"literal":1}}));
    dual["terminals"][0]["modes"] = json!(["eth25", "eth100"]);
    dual["facts"]["rack_units"]["value"] = json!({"literal": 1});
    // Incompatible protocol at an equal rate.
    let mut ib = server.clone();
    ib["id"] = json!("example.server_ib.v1");
    ib["modes"][0]["protocol"] = json!("infiniband");
    // Incompatible interface: the specification maps two physical terminals to `uplink`.
    let mut wide = server.clone();
    wide["id"] = json!("example.server_wide.v1");
    let mut second = wide["terminals"][0].clone();
    second["id"] = json!("nic1");
    second["logical_index"] = json!(1);
    wide["terminals"].as_array_mut().unwrap().push(second);
    wide["interfaces"]["uplink"]["binding"]["terminals"] = json!(["nic0", "nic1"]);
    components.extend([dual, ib, wide]);
    fs::write(
        dir.path().join("devices.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    dir
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&dir.path().join("design.v"))
}

fn substitute(design: &crate::phys::PhysicalTestBuild) -> (&str, &str) {
    let mut right = design
        .components
        .iter()
        .filter(|(path, _)| path.ends_with("right"));
    let (path, bound) = right.next().expect("one substituted device");
    assert!(
        right.next().is_none(),
        "exactly one generate branch elaborates"
    );
    (path.as_str(), bound.specification.id.as_str())
}

#[test]
fn compatible_generate_substitutes_keep_their_exact_specification_identity() {
    for (profile, expected_path, expected_id, height) in [
        (0, "baseline", "example.server.v1", 2),
        (1, "dual_rate", "example.server_dual_rate.v1", 1),
    ] {
        let dir = project(profile, DESIGN);
        let design = compile(&dir)
            .unwrap_or_else(|e| panic!("profile {profile} is a compatible substitute: {e:#}"));
        let (path, id) = substitute(&design);
        assert!(path.contains(expected_path), "{path}");
        assert_eq!(id, expected_id);
        assert_eq!(
            design.components[path].facts["rack_units"].value,
            Some(height),
            "substitute facts come from its own specification, not the replaced device"
        );
        let configs = design.link_configurations();
        let mode = &configs["cable"].mode;
        assert_eq!(
            mode.as_str(),
            "eth100",
            "the shared 100G mode is configured on the cable"
        );
        assert_eq!(design.fabric.connections.len(), 1);
    }
}

#[test]
fn incompatible_generate_substitutes_reject_instead_of_lowering() {
    for (profile, expected) in [
        (2, "no compatible physical protocol mode"),
        (
            3,
            "interface `uplink`: width differs, specification width 2, HDL port width 1",
        ),
    ] {
        let dir = project(profile, DESIGN);
        let error = match compile(&dir) {
            Ok(_) => panic!("profile {profile} lowered an incompatible substitute"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(expected), "profile {profile}: {error}");
    }
}

/// A parse rejection is a typed source diagnostic (located path, line and
/// message); an elaboration rejection is still a Yosys failure log.
enum Expect {
    Parse {
        path: &'static str,
        line: u32,
        message: &'static str,
    },
    Text(&'static str),
}

#[test]
fn module_type_parameters_are_not_invented_syntax() {
    // Standard Verilog has no module-type parameter. Neither a SystemVerilog type
    // parameter nor a string parameter used as a cell type may select a device.
    for (source, expected) in [
        (
            DESIGN.replace(
                "module design #(parameter SERVER_PROFILE = 0);",
                "module design #(parameter SERVER_PROFILE = 0, parameter type DEVICE = server);",
            ),
            Expect::Parse {
                path: "design.v",
                line: 12,
                message: "syntax error",
            },
        ),
        (
            DESIGN
                .replace(
                    "module design #(parameter SERVER_PROFILE = 0);",
                    "module design #(parameter SERVER_PROFILE = 0, parameter DEVICE = \"server\");",
                )
                .replace(
                    "server right(.uplink(right_end));\n    end else if (SERVER_PROFILE == 1)",
                    "DEVICE right(.uplink(right_end));\n    end else if (SERVER_PROFILE == 1)",
                ),
            Expect::Text("Yosys elaborate failed"),
        ),
    ] {
        let dir = project(0, &source);
        let error = match compile(&dir) {
            Ok(_) => panic!("module-type parameter syntax must not elaborate: {source}"),
            Err(error) => error,
        };
        let text = format!("{error:#}");
        match expected {
            Expect::Text(expected) => assert!(text.contains(expected), "{text}"),
            Expect::Parse {
                path,
                line,
                message,
            } => {
                let typed = error
                    .downcast_ref::<fabric_verilog::elaborate::SourceDiagnostic>()
                    .unwrap_or_else(|| panic!("not a SourceDiagnostic: {error:#}"));
                assert_eq!((typed.path.as_str(), typed.line), (path, line), "{typed}");
                assert!(typed.message.contains(message), "{typed}");
            }
        }
    }
}

#[test]
fn topology_parameters_do_not_supply_product_facts() {
    // SERVER_PROFILE belongs to the enclosing topology, not the server module. A fact
    // that names it is not resolved from the parent scope, so it cannot fabricate a value.
    let dir = project(0, DESIGN);
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"][0]["facts"]["rack_units"]["value"] = json!({"parameter":"SERVER_PROFILE"});
    fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let error = match compile(&dir) {
        Ok(_) => panic!("a topology parameter supplied a device fact"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("missing declared HDL parameter SERVER_PROFILE"),
        "{error}"
    );
}
