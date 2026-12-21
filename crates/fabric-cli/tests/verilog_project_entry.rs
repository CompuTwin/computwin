//! RT-ARCH-129 project entry: adjacent `design.json` discovery, explicit manifest
//! entry, mandatory top and declared-input rejection through the production CLI.
use fabric_engine::model_store::{self, Seal, MODEL_FILE, SEAL_FILE};
use std::{fs, path::Path, process::Command};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn project() -> tempfile::TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    dir
}

fn edit_manifest(dir: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let path = dir.join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut manifest);
    fs::write(path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
}

fn build(input: &Path, output: &Path) -> std::process::Output {
    cli()
        .arg("build")
        .arg(input)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap()
}

fn assert_rejected(input: &Path, output: &Path, reason: &str) {
    let built = build(input, output);
    let stderr = String::from_utf8_lossy(&built.stderr);
    assert!(
        !built.status.success(),
        "{} must be rejected",
        input.display()
    );
    assert!(stderr.contains(reason), "expected {reason:?} in:\n{stderr}");
    assert!(
        !output.exists(),
        "a rejected project published {}",
        output.display()
    );
    let validated = cli().arg("validate").arg(input).output().unwrap();
    assert!(
        !validated.status.success(),
        "validate accepted {}",
        input.display()
    );
}

#[test]
fn source_and_manifest_entries_publish_the_same_model_and_validate_and_inspect() {
    let dir = project();
    let out = tempfile::tempdir().unwrap();
    let from_source = out.path().join("source.graph");
    let from_manifest = out.path().join("manifest.graph");
    for (input, output) in [
        (dir.path().join("design.v"), &from_source),
        (dir.path().join("design.json"), &from_manifest),
    ] {
        let built = build(&input, output);
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let validated = cli()
            .arg("validate")
            .arg(&input)
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(
            validated.status.success(),
            "{}",
            String::from_utf8_lossy(&validated.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&validated.stdout).unwrap();
        assert_eq!(report["passed"], true);
    }
    let source_model = fs::read(from_source.join(MODEL_FILE)).unwrap();
    assert_eq!(
        source_model,
        fs::read(from_manifest.join(MODEL_FILE)).unwrap()
    );
    assert_eq!(seal(&from_source), seal(&from_manifest));

    let graph = &from_source;
    let inspect = |input: &Path, detached: bool| {
        let mut command = cli();
        command
            .arg("inspect")
            .arg(input)
            .env("COMPUTWIN_STAGE_TIMING", "1");
        if detached {
            command.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
        }
        let output = command.output().unwrap();
        let stages = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{}: {stages}", input.display());
        for boundary in [
            "flat_hdl_expand",
            "flat_fabric_construct",
            "flat_fabric_expand_full",
            "flat_fabric_expand_stored",
            "flat_fabric_view",
            "flat_model_list_placements",
        ] {
            assert!(!stages.contains(boundary), "{boundary}: {stages}");
        }
        output.stdout
    };
    let expected = inspect(&graph, true);
    for (input, detached) in [
        (dir.path().join("design.v"), false),
        (dir.path().join("design.json"), false),
        (graph.join(MODEL_FILE), true),
    ] {
        assert_eq!(inspect(&input, detached), expected, "{}", input.display());
    }
    let doc: serde_json::Value = serde_json::from_slice(&expected).unwrap();
    assert_eq!(doc["format"], "computwin.model.v1");
    assert!(!doc["producer_facts"]["resolution"].is_null());
    assert!(doc.get("expansion_budget").is_none());
}

#[test]
fn missing_adjacent_manifest_is_rejected() {
    let dir = project();
    fs::remove_file(dir.path().join("design.json")).unwrap();
    assert_rejected(
        &dir.path().join("design.v"),
        &dir.path().join("out.graph"),
        "missing adjacent design.json",
    );
}

#[test]
fn top_selection_is_mandatory() {
    for top in [serde_json::json!(""), serde_json::Value::Null] {
        let dir = project();
        edit_manifest(dir.path(), |m| match &top {
            serde_json::Value::Null => {
                m.as_object_mut().unwrap().remove("top");
            }
            value => m["top"] = value.clone(),
        });
        let reason = if top.is_null() { "top" } else { "explicit top" };
        assert_rejected(
            &dir.path().join("design.json"),
            &dir.path().join("out.graph"),
            reason,
        );
    }
}

#[test]
fn hdl_entry_must_be_declared_by_its_adjacent_manifest() {
    let dir = project();
    fs::copy(dir.path().join("design.v"), dir.path().join("other.v")).unwrap();
    assert_rejected(
        &dir.path().join("other.v"),
        &dir.path().join("out.graph"),
        "not listed in adjacent design.json",
    );
}

#[test]
fn declared_specification_library_and_constraint_inputs_must_exist() {
    for (field, value, reason) in [
        (
            "specifications",
            serde_json::json!(["devices.json", "absent.json"]),
            "missing declared input absent.json",
        ),
        (
            "library_dirs",
            serde_json::json!(["absent-lib"]),
            "missing declared input absent-lib",
        ),
        (
            "constraints",
            serde_json::json!(["absent.tcl"]),
            "missing declared input absent.tcl",
        ),
        (
            "specifications",
            serde_json::json!(["/etc/hosts"]),
            "manifest paths must be relative",
        ),
    ] {
        let dir = project();
        edit_manifest(dir.path(), |m| m[field] = value.clone());
        assert_rejected(
            &dir.path().join("design.v"),
            &dir.path().join("out.graph"),
            reason,
        );
    }
}

#[test]
fn ambiguous_or_unknown_manifest_fields_are_rejected() {
    let dir = project();
    edit_manifest(dir.path(), |m| {
        m["library_paths"] = serde_json::json!(["."])
    });
    let built = build(
        &dir.path().join("design.json"),
        &dir.path().join("out.graph"),
    );
    assert!(
        !built.status.success(),
        "an unknown manifest field was ignored"
    );
    assert!(!dir.path().join("out.graph").exists());
}

#[test]
fn rebuilding_a_shipped_project_over_its_own_output_succeeds() {
    // README.md and examples/README.md build the same documented output path in turn.
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v");
    let out = tempfile::tempdir().unwrap();
    let graph = out.path().join("racktwin-first.graph");
    let first = cli()
        .arg("build")
        .arg(&project)
        .arg("-o")
        .arg(&graph)
        .arg("--emit-evidence")
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let (seal, _) = crate::common::verified_model(&graph);
    let model = fs::read(graph.join(MODEL_FILE)).unwrap();
    assert!(graph.join("elaboration-evidence.json").is_file());
    let second = build(&project, &graph);
    assert!(
        second.status.success(),
        "rebuild over own output failed: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let (rebuilt, _) = crate::common::verified_model(&graph);
    assert_eq!(seal.model_id, rebuilt.model_id);
    assert_eq!(model, fs::read(graph.join(MODEL_FILE)).unwrap());
    assert!(!graph.join("elaboration-evidence.json").exists());
}

/// A project whose server pair lives in a declared library module.
fn library_project() -> tempfile::TempDir {
    let dir = project();
    let source = fs::read_to_string(dir.path().join("design.v")).unwrap();
    let body = "    wire left_end, right_end;\n    server left(.uplink(left_end));\n    server right(.uplink(right_end));\n    fiber cable(.a(left_end), .b(right_end));\n";
    assert!(source.contains(body), "fixture body changed: {source}");
    fs::write(
        dir.path().join("design.v"),
        source.replace(body, "    pair rack();\n"),
    )
    .unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    fs::write(
        dir.path().join("lib/pair.v"),
        format!("module pair;\n{body}endmodule\n"),
    )
    .unwrap();
    edit_manifest(dir.path(), |m| {
        m["library_dirs"] = serde_json::json!(["lib"])
    });
    dir
}

fn seal(graph: &Path) -> Vec<u8> {
    fs::read(graph.join(SEAL_FILE)).unwrap()
}

fn assert_builds(input: &Path, output: &Path) {
    let built = build(input, output);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
}

fn verified_fabric(graph: &Path) -> fabric_model::FabricDef {
    let integrity = Seal::from_json(&seal(graph)).unwrap();
    model_store::read_sealed(&graph.join(MODEL_FILE), &integrity)
        .unwrap()
        .fabric()
        .unwrap()
}

/// RT-ARCH-129 box 4b.
#[test]
fn library_and_specification_edits_rebuild_a_different_model_and_failed_rebuild_leaves_no_current_output(
) {
    let dir = library_project();
    let design = dir.path().join("design.v");
    let out = tempfile::tempdir().unwrap();
    let graph = out.path().join("model.graph");
    assert_builds(&design, &graph);
    let original = seal(&graph);
    let original_model = fs::read(graph.join(MODEL_FILE)).unwrap();

    // (i) A declared library module edit alone rebuilds a different model.
    let library = dir.path().join("lib/pair.v");
    let library_source = fs::read_to_string(&library).unwrap();
    fs::write(
        &library,
        library_source.replace("server right(", "server peer("),
    )
    .unwrap();
    assert_builds(&design, &graph);
    assert_ne!(seal(&graph), original, "library edit must change the model");
    assert!(verified_fabric(&graph)
        .computes
        .iter()
        .any(|device| device.path == "rack/peer"));
    fs::write(&library, &library_source).unwrap();

    // A declared specification edit alone rebuilds a different model.
    let specifications = dir.path().join("devices.json");
    let specification_source = fs::read(&specifications).unwrap();
    let mut specs: serde_json::Value = serde_json::from_slice(&specification_source).unwrap();
    assert_eq!(specs["components"][1]["id"], "example.fiber.v1");
    specs["components"][1]["facts"]["length"]["value"]["literal"] = serde_json::json!(3000);
    fs::write(&specifications, serde_json::to_vec(&specs).unwrap()).unwrap();
    assert_builds(&design, &graph);
    assert_ne!(
        seal(&graph),
        original,
        "specification edit must change the model"
    );
    assert_eq!(
        verified_fabric(&graph).connections[0]
            .length_nm
            .unwrap()
            .nm(),
        3_000_000_000
    );
    fs::write(&specifications, &specification_source).unwrap();

    // Restoring both inputs rebuilds the original model byte-for-byte.
    assert_builds(&design, &graph);
    assert_eq!(seal(&graph), original);
    assert_eq!(fs::read(graph.join(MODEL_FILE)).unwrap(), original_model);

    // (ii) A failed rebuild over the existing output leaves nothing that a
    // client could read as the current model.
    fs::write(&library, library_source.replace("endmodule", "endmodul")).unwrap();
    let failed = build(&design, &graph);
    assert!(
        !failed.status.success(),
        "syntax-broken library must not build"
    );
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(
        stderr.contains("retired"),
        "failure must say the previous output was retired: {stderr}"
    );
    assert!(!graph.exists(), "previous output must not remain current");
    let inspected = cli().arg("inspect").arg(&graph).output().unwrap();
    assert!(
        !inspected.status.success(),
        "inspect returned a stale model after a failed rebuild"
    );
    assert!(
        fs::read_dir(out.path()).unwrap().next().is_none(),
        "no quarantine or staging residue may remain"
    );

    // Negative control: restoring the file rebuilds the original seal.
    fs::write(&library, &library_source).unwrap();
    assert_builds(&design, &graph);
    assert_eq!(seal(&graph), original);
}

/// A failed build never removes an output path that is not a CompuTwin graph.
#[test]
fn failed_build_does_not_touch_an_unowned_output_directory() {
    let dir = library_project();
    let library = dir.path().join("lib/pair.v");
    let source = fs::read_to_string(&library).unwrap();
    fs::write(&library, source.replace("endmodule", "endmodul")).unwrap();
    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("operator");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep.txt"), b"operator data\n").unwrap();
    let failed = build(&dir.path().join("design.v"), &target);
    assert!(!failed.status.success());
    assert_eq!(
        fs::read(target.join("keep.txt")).unwrap(),
        b"operator data\n"
    );
}

/// Build and validate `design` and return both stderr streams; both must fail.
fn rejected_stderr(design: &Path) -> String {
    let out = tempfile::tempdir().unwrap();
    let built = build(design, &out.path().join("model.graph"));
    assert!(!built.status.success(), "a syntax error must not build");
    let validated = cli().arg("validate").arg(design).output().unwrap();
    assert!(
        !validated.status.success(),
        "a syntax error must not validate"
    );
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&built.stderr),
        String::from_utf8_lossy(&validated.stderr)
    )
}

/// The located frontend diagnostic: the project-relative file, the authored
/// line, Yosys's parser message, and no candidate-search outcome or host path.
fn assert_located(stderr: &str, dir: &Path, location: &str) {
    assert_eq!(
        stderr.matches(&format!("{location}: syntax error")).count(),
        2,
        "build and validate must both report {location:?}:\n{stderr}"
    );
    assert!(!stderr.contains("while elaborating candidate"), "{stderr}");
    assert!(!stderr.contains("not proven infeasible"), "{stderr}");
    // The CLI's own INFO log echoes the input argument; the diagnostic must not.
    let host = dir.canonicalize().unwrap();
    for line in stderr.lines().filter(|line| !line.contains("INFO")) {
        assert!(
            !line.contains(host.to_str().unwrap()) && !line.contains(dir.to_str().unwrap()),
            "diagnostics must not carry the host checkout path:\n{stderr}"
        );
    }
}

/// RT-ARCH-340: a frontend syntax error is a located source diagnostic that
/// stops before the candidate search, in a library module, the top-level
/// design and an included file alike.
#[test]
fn frontend_syntax_errors_name_project_relative_file_line_and_message() {
    let stray = |text: &str| {
        text.replace(
            "server right(.uplink(right_end));",
            "server right(.uplink(right_end)));",
        )
    };

    // Library module: `server right(` is line 4 of `lib/pair.v`.
    let dir = library_project();
    let library = dir.path().join("lib/pair.v");
    let source = fs::read_to_string(&library).unwrap();
    assert_eq!(
        source.lines().nth(3),
        Some("    server right(.uplink(right_end));")
    );
    fs::write(&library, stray(&source)).unwrap();
    let stderr = rejected_stderr(&dir.path().join("design.v"));
    assert_located(&stderr, dir.path(), "lib/pair.v:4");
    // The structured diagnostic carries the same typed document reference.
    let report = cli()
        .args(["validate", "--format", "json"])
        .arg(dir.path().join("design.v"))
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["class"], "authoring_error", "{report}");
    let digest = format!(
        "{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(fs::read(&library).unwrap())
    );
    assert_eq!(
        report["diagnostics"][0]["source_refs"],
        serde_json::json!([{"document": {"path": "lib/pair.v", "sha256": digest}, "line": 4}]),
        "{report}"
    );

    // The ticket's `endmodul` typo names the same file and Yosys's message.
    fs::write(&library, source.replace("endmodule", "endmodul")).unwrap();
    let stderr = rejected_stderr(&dir.path().join("design.v"));
    assert!(stderr.contains("lib/pair.v:"), "{stderr}");
    assert!(
        stderr.contains(": syntax error, unexpected end of file"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("did not establish a candidate"),
        "{stderr}"
    );

    // Top-level design: `server right(` is line 8 of the fixture.
    let dir = project();
    let design = dir.path().join("design.v");
    let source = fs::read_to_string(&design).unwrap();
    assert_eq!(
        source.lines().nth(7),
        Some("    server right(.uplink(right_end));")
    );
    fs::write(&design, stray(&source)).unwrap();
    let stderr = rejected_stderr(&design);
    assert_located(&stderr, dir.path(), "design.v:8");
    // The same located diagnostic passes through a search unchanged.
    edit_manifest(dir.path(), |m| {
        m["parameter_domains"] = serde_json::json!({"MANAGEMENT": [0, 1]})
    });
    let stderr = rejected_stderr(&design);
    assert_located(&stderr, dir.path(), "design.v:8");

    // Included file inside a library module: line 3 of `inc/pair_body.vh`.
    let dir = library_project();
    let library = dir.path().join("lib/pair.v");
    let source = fs::read_to_string(&library).unwrap();
    let body = source
        .strip_prefix("module pair;\n")
        .and_then(|rest| rest.strip_suffix("endmodule\n"))
        .unwrap()
        .to_owned();
    fs::create_dir(dir.path().join("inc")).unwrap();
    fs::write(dir.path().join("inc/pair_body.vh"), stray(&body)).unwrap();
    assert_eq!(
        body.lines().nth(2),
        Some("    server right(.uplink(right_end));")
    );
    fs::write(
        &library,
        "module pair;\n`include \"pair_body.vh\"\nendmodule\n",
    )
    .unwrap();
    edit_manifest(dir.path(), |m| {
        m["include_dirs"] = serde_json::json!(["inc"])
    });
    let stderr = rejected_stderr(&dir.path().join("design.v"));
    assert_located(&stderr, dir.path(), "inc/pair_body.vh:3");

    // Control: a parsable design that fails only while elaborating a candidate
    // (an instance of an undeclared module) keeps the candidate-search outcome.
    let dir = project();
    let design = dir.path().join("design.v");
    let source = fs::read_to_string(&design).unwrap();
    fs::write(
        &design,
        source.replace(
            "    server right(",
            "    missing_module extra();\n    server right(",
        ),
    )
    .unwrap();
    // Without a search, the root cause stands alone: no candidate context,
    // and not a located syntax error.
    let stderr = rejected_stderr(&design);
    let first = stderr
        .lines()
        .find(|line| line.starts_with("Error: "))
        .unwrap_or_else(|| panic!("no Error line:\n{stderr}"));
    assert!(first.contains("missing_module"), "{stderr}");
    assert!(!stderr.contains("candidate"), "{stderr}");
    assert!(!stderr.contains(": syntax error"), "{stderr}");
    // Under a two-value domain over a declared parameter, the same failure
    // keeps the inconclusive candidate-search outcome.
    let source = fs::read_to_string(&design).unwrap();
    fs::write(
        &design,
        source.replace(
            "module design;",
            "module design #(parameter MANAGEMENT = 0);",
        ),
    )
    .unwrap();
    edit_manifest(dir.path(), |m| {
        m["parameter_domains"] = serde_json::json!({"MANAGEMENT": [0, 1]})
    });
    let stderr = rejected_stderr(&design);
    assert!(stderr.contains("while elaborating candidate"), "{stderr}");
    assert!(stderr.contains("not proven infeasible"), "{stderr}");
}
