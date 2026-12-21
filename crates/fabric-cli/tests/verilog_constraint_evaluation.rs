//! Authored Tcl remains discoverable beside the normalized verdicts.
use fabric_engine::model_store::{self, Seal};
use fabric_verilog::constraints::{ConstraintObligation, ConstraintValue, ObjectKind};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn project(stage: &Path, name: &str) -> PathBuf {
    let workspace = crate::common::workspace_root();
    for shared in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(workspace.join(shared), stage.join(shared)).unwrap();
    }
    let source = stage.join("examples/designs").join(name);
    fs::create_dir_all(&source).unwrap();
    for filename in ["design.v", "design.json", "components.v", "constraints.tcl"] {
        let original = workspace.join("examples/designs").join(name).join(filename);
        if original.is_file() {
            fs::copy(original, source.join(filename)).unwrap();
        }
    }
    source
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn ok(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn bound(_manifest: &Path) {}

fn build(source: &Path, graph: &Path) {
    ok(cli()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(graph)
        .output()
        .unwrap());
}

fn inspect(input: &Path, detached: bool) -> Vec<u8> {
    let mut command = cli();
    command.arg("inspect").arg(input);
    if detached {
        command.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
    }
    ok(command.output().unwrap())
}

#[test]
fn normalized_inspection_preserves_the_evaluated_root_and_tcl_identity() {
    for bounded in [false, true] {
        let stage = tempfile::tempdir().unwrap();
        let source = project(stage.path(), "minimal-leaf-spine");
        fs::write(
            source.join("constraints.tcl"),
            "set_property RT_PHYSICAL_PORT nic0 [get_pins {hosts[0]/server/uplink}]\n",
        )
        .unwrap();
        let design = source.join("design.v");
        let manifest = source.join("design.json");
        if bounded {
            bound(&manifest);
        }
        let graph = stage.path().join("native.graph");
        build(&manifest, &graph);
        let actual = inspect(&manifest, false);
        assert!(actual == inspect(&design, false));
        let value: Value = serde_json::from_slice(&actual).unwrap();
        let capture = &value["producer_facts"]["constraint_evaluation"];
        assert!(value["producer_facts"].get("constraints").is_none());
        assert!(!capture["root"]["tcl_version"].as_str().unwrap().is_empty());
        assert!(capture["root"]["source_documents"]
            .as_object()
            .unwrap()
            .contains_key("constraints.tcl"));
        let obligations: Vec<ConstraintObligation> =
            serde_json::from_value(capture["root"]["obligations"].clone()).unwrap();
        assert_eq!(obligations.len(), 1);
        assert_eq!(obligations[0].target, "hosts[0]/server/uplink");
        assert_eq!(obligations[0].kind, ObjectKind::Pin);
        assert_eq!(
            obligations[0].property,
            fabric_verilog::constraints::ConstraintProperty::PhysicalPort
        );
        assert_eq!(obligations[0].value, ConstraintValue::Text("nic0".into()));
        assert_eq!(capture["blocks"], json!({}));
        assert!(capture.get("retained_root").is_none());
        fs::remove_dir_all(source).unwrap();
        assert!(actual == inspect(&graph, true));
        assert!(actual == inspect(&graph.join("model.sqlite"), true));
    }
}

#[test]
fn authored_lanes_share_one_capture_per_definition() {
    let stage = tempfile::tempdir().unwrap();
    let source = project(stage.path(), "lane-shuffle-800g");
    let design = source.join("design.v");
    let manifest = source.join("design.json");
    let single_value: Value = serde_json::from_slice(&inspect(&manifest, false)).unwrap();
    let single_capture = &single_value["producer_facts"]["constraint_evaluation"];
    let single_blocks = single_capture["blocks"].as_object().unwrap();
    assert_eq!(single_blocks.len(), 1);
    let single_block = single_blocks.values().next().unwrap();
    assert_eq!(single_block["definition"], "ls8_plane");
    assert_eq!(single_block["placements"], "1");
    let single_recorded = single_block["obligations"].as_array().unwrap();
    assert_eq!(single_recorded.len(), 30);

    let source_text = fs::read_to_string(&design).unwrap();
    assert!(source_text.contains("    ls8_plane plane();"));
    fs::write(
        &design,
        source_text.replace(
            "    ls8_plane plane();",
            "    ls8_plane first();\n    ls8_plane second();",
        ),
    )
    .unwrap();
    bound(&manifest);
    let graph = stage.path().join("native.graph");
    build(&manifest, &graph);
    let source_json = inspect(&manifest, false);
    assert!(source_json == inspect(&graph, true));
    let value: Value = serde_json::from_slice(&source_json).unwrap();
    let capture = &value["producer_facts"]["constraint_evaluation"];
    assert_eq!(
        capture["root"]["tcl_version"],
        single_capture["root"]["tcl_version"]
    );
    assert_eq!(capture["root"]["obligations"], json!([]));
    let blocks = capture["blocks"].as_object().unwrap();
    assert_eq!(blocks.len(), 1);
    let block = blocks.values().next().unwrap();
    assert_eq!(block["definition"], "ls8_plane");
    assert_eq!(block["placements"], "2");
    let recorded = block["obligations"].as_array().unwrap();
    assert_eq!(recorded.len(), 30);
    assert_eq!(recorded, single_recorded);
    for (ordinal, raw) in recorded.iter().enumerate() {
        assert_eq!(raw["ordinal"], ordinal);
        let clause: ConstraintObligation =
            serde_json::from_value(raw["obligation"].clone()).unwrap();
        assert!(clause.scope.is_none());
        assert!(!clause.target.starts_with("first/") && !clause.target.starts_with("second/"));
        assert!(!clause.target.starts_with("first:") && !clause.target.starts_with("second:"));
        if let ConstraintValue::PinReferences { pins }
        | ConstraintValue::CellReferences { cells: pins } = &clause.value
        {
            for pin in pins {
                assert!(!pin.starts_with("first/") && !pin.starts_with("second/"));
            }
        }
    }

    let model = graph.join("model.sqlite");
    let seal = Seal::from_json(&fs::read(graph.join("trust/model.sqlite.json")).unwrap()).unwrap();
    let mut stored = model_store::read_sealed(&model, &seal).unwrap();
    assert!(!stored.producer.contains_key("constraints"));
    let capture = stored.producer.get_mut("constraint_evaluation").unwrap();
    capture["root"]["source_documents"]["constraints.tcl"] = json!("0".repeat(64));
    let error =
        fabric_engine::term_graph::producer_fact(&stored, "constraint_evaluation").unwrap_err();
    assert!(
        error.to_string().contains("uncaptured source digest"),
        "{error:#}"
    );
}

#[test]
fn source_replay_rejects_a_resealed_altered_tcl_capture() {
    let stage = tempfile::tempdir().unwrap();
    let source = project(stage.path(), "minimal-leaf-spine");
    let manifest = source.join("design.json");
    let graph = stage.path().join("native.graph");
    build(&manifest, &graph);
    let model = graph.join("model.sqlite");
    let seal = Seal::from_json(&fs::read(graph.join("trust/model.sqlite.json")).unwrap()).unwrap();
    let altered = stage.path().join("altered.graph");
    fs::create_dir_all(altered.join("trust")).unwrap();
    fs::copy(
        graph.join("trust/authority.json"),
        altered.join("trust/authority.json"),
    )
    .unwrap();
    let file = altered.join("model.sqlite");
    fs::copy(&model, &file).unwrap();
    let db = rusqlite::Connection::open(&file).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE assessment SET result=json_set(result,'$.root.tcl_version','9.9.9')
             WHERE name='constraint_evaluation' AND json_extract(result,'$.root.tcl_version')!='9.9.9'",
            [],
        ).unwrap(),
        1
    );
    drop(db);
    let different = model_store::physical::seal(&file).unwrap();
    assert_ne!(different.model_id, seal.model_id);
    fs::write(
        altered.join("trust/model.sqlite.json"),
        different.to_json().unwrap(),
    )
    .unwrap();
    let diagnostic: Value = serde_json::from_slice(&inspect(&altered, true)).unwrap();
    assert_eq!(
        diagnostic["producer_facts"]["constraint_evaluation"]["root"]["tcl_version"],
        "9.9.9"
    );
    let replay = cli()
        .arg("validate")
        .arg(&altered)
        .arg("--sources")
        .arg(&manifest)
        .output()
        .unwrap();
    assert_eq!(replay.status.code(), Some(1));
    let error = String::from_utf8(replay.stderr).unwrap();
    assert!(error.contains("the model was not built from these sources"));
    assert!(error.contains(&different.model_id));
    assert!(error.contains(&seal.model_id));
}
