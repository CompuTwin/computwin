use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
fn project(fixture: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog")
        .join(fixture);
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(root.join(name), dir.path().join(name)).unwrap();
    }
    edit_json(&dir.path().join("design.json"), |v| {
        v["constraints"] = json!(["requirements.tcl"])
    });
    dir
}
fn edit_json(path: &Path, change: impl FnOnce(&mut Value)) {
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    change(&mut value);
    fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}
fn failure(dir: &Path, script: &str) -> Value {
    fs::write(dir.join("requirements.tcl"), script).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(dir.join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(v["authority"]["evidence_level"], "diagnostic_only");
    assert!(v.get("model").is_none() && v.get("snapshot").is_none());
    v
}
#[test]
fn named_domain_errors_link_actual_declarations_without_synthetic_locations() {
    let dir = project("direct");
    for script in [
        "create_network_domain {plane/[0]}\n",
        "create_network_domain {plane/[0]}\ncreate_network_domain {plane/[0]}\n",
    ] {
        let v = failure(dir.path(), script);
        assert_eq!(v["class"], "invalid_constraint", "{v}");
        if script.lines().count() == 2 {
            assert_eq!(v["diagnostics"][0]["source_refs"][0]["line"], 2);
        }
        let declaration = &v["diagnostics"][0]["declarations"][0];
        assert_eq!(declaration["name"], "plane/[0]", "{v}");
        assert_eq!(
            declaration["id"],
            format!(
                "{:x}",
                Sha256::digest(
                    serde_json::to_vec(&("computwin.network-domain.v1", "plane/[0]")).unwrap()
                )
            )
        );
        assert_eq!(declaration["source_refs"][0]["line"], 1);
        assert_eq!(
            declaration["source_refs"][0]["document"]["sha256"],
            format!("{:x}", Sha256::digest(script))
        );
    }
    let partial = failure(dir.path(), "create_network_domain {plane/[0]}\nset_property RT_MAX_HOP_COUNT 1 [get_domains {plane/[0]}]\n");
    assert_eq!(partial["class"], "invalid_constraint");
    assert_eq!(
        partial["diagnostics"][0]["obligations"][0]["property"],
        "RT_MAX_HOP_COUNT"
    );
    assert_eq!(
        partial["diagnostics"][0]["obligations"][0]["source_refs"][0]["line"],
        2
    );
    let v = failure(
        dir.path(),
        "set_property RT_MAX_HOP_COUNT 1 [get_domains absent]\n",
    );
    assert_eq!(v["class"], "infeasible");
    assert!(v["diagnostics"][0].get("declarations").is_none(), "{v}");
}
#[test]
fn duplicate_pool_selection_retains_both_exact_port_obligations() {
    let dir = project("direct");
    let path = dir.path().join("design.v");
    let hdl=fs::read_to_string(&path).unwrap().replace("server(inout wire uplink)","server(inout wire [1:0] uplink)").replace("wire left_end, right_end;","wire [1:0] left_end, right_end;").replace("fiber cable(.a(left_end), .b(right_end));","fiber cable(.a(left_end[0]), .b(right_end[0])); fiber cable2(.a(left_end[1]), .b(right_end[1]));");
    fs::write(path, hdl).unwrap();
    edit_json(&dir.path().join("devices.json"), |v| {
        v["components"][0]["interfaces"]["uplink"]["binding"] =
            json!({"kind":"pool","width":2,"allowed":["nic0","nic1"]});
        let mut terminal = v["components"][0]["terminals"][0].clone();
        terminal["id"] = json!("nic1");
        terminal["logical_index"] = json!(1);
        v["components"][0]["terminals"]
            .as_array_mut()
            .unwrap()
            .push(terminal);
    });
    let v=failure(dir.path(),"set_property RT_PHYSICAL_PORT nic0 [get_pins {left/uplink[0]}]\nset_property RT_PHYSICAL_PORT nic0 [get_pins {left/uplink[1]}]\nset_property RT_PHYSICAL_PORT nic1 [get_pins {right/uplink[0]}]\n");
    assert_eq!(v["class"], "infeasible", "{v}");
    let clauses = v["diagnostics"][0]["obligations"].as_array().unwrap();
    assert_eq!(clauses.len(), 2, "{v}");
    for (index, clause) in clauses.iter().enumerate() {
        assert_eq!(clause["target"], format!("left/uplink[{index}]"));
        assert_eq!(clause["source_refs"][0]["line"], index + 1);
    }

    let path = dir.path().join("design.v");
    let hdl = fs::read_to_string(&path)
        .unwrap()
        .replace(
            "inout wire [1:0] uplink",
            "inout wire uplink, inout wire backup",
        )
        .replace(
            ".uplink(left_end)",
            ".uplink(left_end[0]), .backup(left_end[1])",
        )
        .replace(
            ".uplink(right_end)",
            ".uplink(right_end[0]), .backup(right_end[1])",
        );
    fs::write(path, hdl).unwrap();
    edit_json(&dir.path().join("devices.json"), |v| {
        v["components"][0]["interfaces"]["uplink"]["binding"]["width"] = json!(1);
        let mut backup = v["components"][0]["interfaces"]["uplink"].clone();
        backup["binding"]["allowed"] = json!(["nic0"]);
        v["components"][0]["interfaces"]["backup"] = backup;
    });
    let v = failure(
        dir.path(),
        "set_property RT_PHYSICAL_PORT nic0 [get_pins left/uplink]\n",
    );
    assert_eq!(v["class"], "infeasible", "{v}");
    assert!(v["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("port-pool assignment"));
    assert_eq!(
        v["diagnostics"][0]["obligations"][0]["target"],
        "left/uplink"
    );
}
#[test]
fn passive_path_rejection_retains_clauses_and_distinguishes_unknown_tuple_facts() {
    let dir = project("panels");
    edit_json(&dir.path().join("devices.json"), |v| {
        for component in v["components"].as_array_mut().unwrap() {
            if !component["modes"].is_array() {
                continue;
            }
            let mut mode = component["modes"][0].clone();
            mode["id"] = json!("eth200");
            mode["rate_bps"] = json!({"literal":200000000000_u64});
            component["modes"].as_array_mut().unwrap().push(mode);
            for terminal in component["terminals"].as_array_mut().unwrap() {
                terminal["modes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("eth200"));
            }
        }
    });
    let v=failure(dir.path(),"set_property RT_REQUIRE_MODE eth100 [get_nets {rack/left_ports[0]}]\nset_property RT_REQUIRE_MODE eth200 [get_nets {rack/right_ports[0]}]\n");
    assert_eq!(v["class"], "infeasible", "{v}");
    assert_eq!(
        v["diagnostics"][0]["obligations"].as_array().unwrap().len(),
        2,
        "{v}"
    );
    edit_json(&dir.path().join("devices.json"), |v| {
        let mut trunk = v["components"][1].clone();
        trunk["id"] = json!("fixture.unknown-trunk.v1");
        for mode in trunk["modes"].as_array_mut().unwrap() {
            mode["lanes"] = json!({"unknown":"not specified"});
        }
        for component in v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|component| component["kind"] == "panel")
        {
            let mut mode = component["modes"][0].clone();
            mode["id"] = json!("unknown_eth100");
            mode["lanes"] = json!({"unknown":"not specified"});
            component["modes"].as_array_mut().unwrap().push(mode);
            for terminal in component["terminals"].as_array_mut().unwrap() {
                terminal["modes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("unknown_eth100"));
            }
        }
        v["components"].as_array_mut().unwrap().push(trunk);
    });
    let path = dir.path().join("design.v");
    let hdl = fs::read_to_string(&path)
        .unwrap()
        .replace("fiber trunk(", "unknown_fiber trunk(");
    fs::write(path,format!("(* blackbox, rt_spec=\"fixture.unknown-trunk.v1\" *) module unknown_fiber(inout wire a,b); endmodule\n{hdl}")).unwrap();
    let v = failure(
        dir.path(),
        "set_property RT_REQUIRE_MODE eth100 [get_nets {rack/left_ports[0]}]\n",
    );
    assert_eq!(v["class"], "incomplete_facts", "{v}");
    assert_eq!(
        v["diagnostics"][0]["obligations"][0]["target"],
        "rack/left_ports[0]"
    );
}
