//! Standalone machines retain optional NICs without inventing external cabling.
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn project(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../examples/designs/{name}/design.v"))
}
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
fn copy_project(destination: &Path) {
    for name in [
        "design.v",
        "design.json",
        "components.v",
        "specifications.json",
    ] {
        fs::copy(project("numa").with_file_name(name), destination.join(name)).unwrap();
    }
}
fn edit_json(path: &Path, edit: impl FnOnce(&mut Value)) {
    let mut value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}

#[test]
fn standalone_machine_projects_validate_build_and_inspect_with_optional_nics() {
    for name in ["numa", "numa-interleaved"] {
        let checked = cli()
            .arg("validate")
            .arg(project(name))
            .args(["--format", "json"])
            .output()
            .unwrap();
        success(&checked);
        let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
        assert_eq!(report["passed"], true);
        let dir = tempfile::tempdir().unwrap();
        let graph = crate::common::build(dir.path(), name);
        let (fabric, inspected) = crate::common::inspect_sealed_fixture(&graph);
        assert!(fabric.get("validation_scope").is_none());
        assert_eq!(inspected["inventory"]["computes"], 1);
        assert_eq!(fabric["computes"][0]["ports"][0]["path"], "host/nic0");
        assert_eq!(fabric["connections"], json!([]));
        assert!(fabric["computes"][0]["height_u"].is_null());
        assert_eq!(
            fabric["internal_topology"]["instances"][0]["topology"]["components"]
                .as_array()
                .unwrap()
                .len(),
            17
        );
    }
}

#[test]
fn a_manifest_cannot_select_a_validation_scope() {
    let dir = tempfile::tempdir().unwrap();
    copy_project(dir.path());
    edit_json(&dir.path().join("design.json"), |v| {
        v["validation_scope"] = json!("machine");
    });
    let output = cli()
        .arg("validate")
        .arg(dir.path().join("design.v"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unknown field") && stderr.contains("validation_scope"),
        "{stderr}"
    );
}

#[test]
fn required_interfaces_of_a_standalone_machine_stay_mandatory() {
    for (id, interface) in [
        ("configured.numa.contiguous.v1", "uplink"),
        ("configured.numa.nic.v1", "fabric"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        copy_project(dir.path());
        edit_json(&dir.path().join("specifications.json"), |v| {
            let component = v["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["id"] == id)
                .unwrap();
            component["interfaces"][interface]["required"] = json!(true);
        });
        let output = cli()
            .arg("build")
            .arg(dir.path().join("design.v"))
            .arg("-o")
            .arg(dir.path().join("invalid.graph"))
            .output()
            .unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("required physical endpoint") && stderr.contains("unconnected"),
            "{stderr}"
        );
        assert!(!dir.path().join("invalid.graph").exists());
    }
}

#[test]
fn multiple_standalone_machines_do_not_assert_external_reachability() {
    let dir = tempfile::tempdir().unwrap();
    copy_project(dir.path());
    let source_path = dir.path().join("design.v");
    let source = fs::read_to_string(&source_path).unwrap().replace(
        "rt_numa_host host(.uplink(fabric));",
        "rt_numa_host host(.uplink(fabric));\nwire second_fabric;\nrt_numa_host second(.uplink(second_fabric));",
    );
    fs::write(&source_path, source).unwrap();
    let graph = dir.path().join("machines.graph");
    success(
        &cli()
            .arg("build")
            .arg(&source_path)
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap(),
    );
    // Reopening the persisted graph must preserve the same obligations without HDL.
    success(
        &cli()
            .env("COMPUTWIN_YOSYS", "/does/not/exist")
            .arg("validate")
            .arg(&graph)
            .output()
            .unwrap(),
    );
    let inspected = cli().arg("inspect").arg(&graph).output().unwrap();
    success(&inspected);
    let model: Value = serde_json::from_slice(&inspected.stdout).unwrap();
    assert_eq!(model["inventory"]["computes"], 2);
    let terms = &model["terms"];
    let root = terms["root_term"].as_u64().unwrap().to_string();
    let cells = terms["definitions"][root]["cells"].as_array().unwrap();
    let hosts: Vec<_> = cells
        .iter()
        .filter(|cell| cell["module"] == "rt_numa_host")
        .collect();
    assert_eq!(hosts.len(), 2);
    assert_eq!(hosts[0]["name"], "host");
    assert_eq!(hosts[1]["name"], "second");
    let shared = hosts[0]["term"].as_u64().unwrap();
    assert_eq!(hosts[1]["term"], shared);
    assert_eq!(terms["definitions"][shared.to_string()]["placements"], "2");
}

#[test]
fn machine_without_external_interfaces_builds_without_fabricated_nics() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"),
        "(* rt_spec=\"standalone.computer.v1\" *) module host; endmodule\nmodule design; host node(); endmodule\n").unwrap();
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&json!({
            "format": "computwin.design.v1", "top": "design",
            "sources": ["design.v"], "specifications": ["specifications.json"]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(dir.path().join("specifications.json"), serde_json::to_vec(&json!({
        "format": "computwin.specifications.v1", "components": [{
            "id": "standalone.computer.v1", "revision": "1", "kind": "computer",
            "source": {"title": "Explicit computer inventory without supplied interfaces", "reference": "test", "revision": "1"}
        }]
    })).unwrap()).unwrap();
    let graph = dir.path().join("machine.graph");
    success(
        &cli()
            .arg("build")
            .arg(dir.path().join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap(),
    );
    let (anchored_seal, _) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&dir.path().join("design.v"), &anchored_seal);
    for name in ["design.v", "design.json", "specifications.json"] {
        fs::remove_file(dir.path().join(name)).unwrap();
    }

    use fabric_engine::model_store;
    let seal = model_store::Seal::from_json(&fs::read(graph.join(model_store::SEAL_FILE)).unwrap())
        .unwrap();
    let saved = model_store::read_sealed(&graph.join(model_store::MODEL_FILE), &seal).unwrap();
    let fabric = saved.flat_view().unwrap().fabric;
    assert_eq!(fabric.computes.len(), 1);
    let node = &fabric.computes[0];
    assert_eq!(node.path, "node");
    assert_eq!(node.num_nics, 0);
    assert!(node.ports.is_empty());
    assert!(fabric.connections.is_empty());

    let output = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .args(["target", "query"])
        .arg(&graph)
        .args([
            "--operation",
            "connections",
            "--arguments",
            r#"{"entity":{"kind":"device","path":"node"},"direction":"both"}"#,
            "--json",
        ])
        .output()
        .unwrap();
    success(&output);
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["items"], json!([]));
}

// RT-ARCH-799 slice G1: there is no validation scope. Each check applies when
// its subject exists, so a design with no computer, no switch and no cable
// validates and builds, and says plainly that it has no reachability subject.

fn spec_source() -> Value {
    json!({"title": "Illustrative fixture", "reference": "fixture", "revision": "1"})
}

fn electrical_terminal_part(id: &str, kind: &str) -> Value {
    let interface = |terminal: &str| {
        json!({"direction": "inout", "granularity": "link",
               "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
    };
    if kind == "internal_link" {
        return json!({"id": id, "revision": "1", "kind": kind, "source": spec_source(),
            "interfaces": {"a": interface("a"), "b": interface("b")},
            "terminals": [{"id": "a", "modes": ["e"]}, {"id": "b", "modes": ["e"]}],
            "modes": [{"id": "e", "protocol": "electrical"}], "facts": {},
            "internal_link": {"protocol": "electrical", "mode": "e",
                              "topology": "point_to_point", "bidirectional": true}});
    }
    json!({"id": id, "revision": "1", "kind": kind, "source": spec_source(),
           "interfaces": {"p": interface("p")},
           "terminals": [{"id": "p", "modes": ["e"]}],
           "modes": [{"id": "e", "protocol": "electrical"}], "facts": {}})
}

fn container_part(id: &str, kind: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": kind, "source": spec_source(),
           "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
}

/// A board directly in a rack, no computer anywhere, owning one trace between two chips.
fn board_in_rack_project(dir: &Path) -> PathBuf {
    fs::write(
        dir.join("design.v"),
        r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2;
    chip c1(.p(w1));
    chip c2(.p(w2));
    trace l(.a(w1), .b(w2));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.join("devices.json"),
        json!({"format": "computwin.specifications.v1", "components": [
            container_part("fx.rack.v1", "rack"),
            container_part("fx.board.v1", "board"),
            electrical_terminal_part("fx.chip.v1", "memory_chip"),
            electrical_terminal_part("fx.trace.v1", "internal_link"),
        ]})
        .to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "specifications": ["devices.json"]})
        .to_string(),
    )
    .unwrap();
    dir.join("design.v")
}

#[test]
fn a_board_in_a_rack_with_no_computer_validates_and_builds() {
    let dir = tempfile::tempdir().unwrap();
    let design = board_in_rack_project(dir.path());
    let checked = cli()
        .arg("validate")
        .arg(&design)
        .args(["--format", "json"])
        .output()
        .unwrap();
    success(&checked);
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["passed"], true, "{report}");
    // Reachability has no subject here: an explicit informational row, not a
    // failure and not a silent pass.
    let text = report.to_string();
    assert!(text.contains("no reachability subject"), "{text}");
    let graph = dir.path().join("board.graph");
    success(
        &cli()
            .arg("build")
            .arg(&design)
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap(),
    );
    success(&cli().arg("validate").arg(&graph).output().unwrap());
}

#[test]
fn a_nic_with_no_attachment_carries_no_pair_obligation_beside_a_cabled_pair() {
    // Two servers are cabled to each other; a third has an optional uplink
    // attached to nothing. The third owes no reachability to the pair and the
    // pair still owes it to each other. NIC coverage still reports the third,
    // because this design declares a network.
    let dir = tempfile::tempdir().unwrap();
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    edit_json(&dir.path().join("devices.json"), |v| {
        let components = v["components"].as_array_mut().unwrap();
        let mut optional = components
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        optional["id"] = json!("example.optional_server.v1");
        optional["interfaces"]["uplink"]["required"] = json!(false);
        components.push(optional);
    });
    let design = dir.path().join("design.v");
    let text = fs::read_to_string(&design).unwrap().replace(
        "    fiber cable",
        "    wire third_end;\n    optional_server third(.uplink(third_end));\n    fiber cable",
    ) + "(* blackbox, rt_spec = \"example.optional_server.v1\" *)\nmodule optional_server(inout wire uplink); endmodule\n";
    fs::write(&design, text).unwrap();
    let checked = cli()
        .arg("validate")
        .arg(&design)
        .args(["--format", "json"])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    let text = report.to_string();
    assert!(text.contains("E2:NicCoverage"), "{text}");
    assert!(!text.contains("unreachable"), "{text}");
    let reachability = text
        .find("graph.full_mesh_reachability")
        .map(|at| &text[at..])
        .unwrap();
    // No domain is authored, so the tool inferred them: the row says so, and does not count the
    // NIC that no cable reaches as reachable (RT-ARCH-808 finding 3).
    assert!(reachability.contains("inferred domain"), "{text}");
    assert!(
        reachability.contains("1 NIC not cabled, not assessed"),
        "{text}"
    );
    assert!(!reachability.contains("declared domain"), "{text}");
}
