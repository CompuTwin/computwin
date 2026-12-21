//! RT177: native build retains authored Plane identity in source-free GraphIR.
//! Native diagnostic model admission is not a captured-source refinement claim.
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

#[test]
fn native_build_and_source_free_reopen_preserve_plane_ordinals() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir(&source).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    fs::copy(fixture.join("design.json"), source.join("design.json")).unwrap();
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    for (id, kind, fact) in [
        ("scope.row", "row", None),
        (
            "scope.plane",
            "plane",
            Some(json!({"parameter":"IDENTITY"})),
        ),
        (
            "scope.unknown",
            "plane",
            Some(json!({"unknown":"not authored"})),
        ),
        ("scope.absent", "plane", None),
    ] {
        let mut spec = json!({"id":id,"kind":kind,"revision":"1","source":{"title":"Plane identity test","reference":"fixture","revision":"1"}});
        if let Some(value) = fact {
            spec["facts"] = json!({"logical_plane_ordinal":{"value":value,"unit":"ordinal"}});
        }
        specs["components"].as_array_mut().unwrap().push(spec);
    }
    fs::write(source.join("devices.json"), specs.to_string()).unwrap();
    let design = fs::read_to_string(fixture.join("design.v"))
        .unwrap()
        .replace(
        "module design;",
        "module design; group owner_a(); group owner_b(); unknown plane_77(); absent plane_88();",
    );
    fs::write(
        source.join("design.v"),
        format!(
            r#"{design}
(* rt_spec="scope.plane" *) module plane #(parameter IDENTITY=0); endmodule
(* rt_spec="scope.unknown" *) module unknown; endmodule
(* rt_spec="scope.absent" *) module absent; endmodule
(* rt_spec="scope.row" *) module group;
  plane #(.IDENTITY(17)) alpha(); plane #(.IDENTITY(0)) omega();
endmodule
"#
        ),
    )
    .unwrap();
    let path = dir.path().join("native.graph");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    fs::remove_dir_all(source).unwrap();
    let (graph, _index) = crate::common::graph_of_saved_model(&path);
    for (name, expected) in [
        ("owner_a/alpha", Some(17)),
        ("owner_a/omega", Some(0)),
        ("owner_b/alpha", Some(17)),
        ("owner_b/omega", Some(0)),
        ("plane_77", None),
        ("plane_88", None),
    ] {
        assert_eq!(
            graph
                .hierarchy_node(fabric_graph::HierarchyNodeId::from_stable_name(name))
                .unwrap()
                .unwrap()
                .logical_plane_ordinal(),
            expected,
            "{name}"
        );
    }
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("inspect")
        .arg(&path)
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
