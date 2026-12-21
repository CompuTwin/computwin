//! Integration tests for the `racktwin build` validation gate and graph
//! publication safety, on native Verilog projects.
//!
//! `build` passes its one staged GraphIR to the same check body `validate`
//! uses and publishes only when `report.passed` is true, so build/validate
//! agreement holds by construction. The publication tests pin that a rejected
//! or hostile output target is never replaced.

use crate::common;

use common::{direct_project, failing_project, workspace_root};
use std::path::{Path, PathBuf};
use std::process::Command;

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

#[cfg(unix)]
fn with_trailing_separator(path: &Path) -> PathBuf {
    let mut path = path.as_os_str().to_os_string();
    path.push("/");
    path.into()
}

fn build(input: &Path, output: &Path) -> std::process::Output {
    computwin()
        .arg("build")
        .arg(input)
        .arg("-o")
        .arg(output)
        .output()
        .expect("run computwin build")
}

/// Sanity check on the fixture itself: plain `validate` must reject it with
/// the specific Error-severity finding, so the gate tests below stay meaningful.
#[test]
fn failing_project_fails_plain_validate() {
    let design = failing_project();
    let out = computwin()
        .args(["validate", design.to_str().unwrap()])
        .output()
        .expect("run computwin validate");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success(),
        "fixture must fail plain validate for this test file to be meaningful.\nstdout:\n{stdout}"
    );
    assert!(stdout.contains("E2:NicCoverage"), "{stdout}");
}

#[test]
fn build_refuses_design_that_fails_validate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let design = failing_project();
    let out_path = dir.path().join("out.graph");
    let out = computwin()
        .args(["build", design.to_str().unwrap(), "-o"])
        .arg(&out_path)
        .arg("--emit-evidence")
        .output()
        .expect("run computwin build");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "build must fail on Error-severity findings.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !out_path.exists(),
        "no artifact must be written when validation fails"
    );
    assert!(
        std::fs::read_dir(dir.path())
            .expect("read build test directory")
            .next()
            .is_none(),
        "validation failure must clean up its staged graph"
    );
    assert!(
        stderr.contains("[E2:NicCoverage] 64 compute NICs not in any connection"),
        "expected the NIC coverage finding on stderr, got:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
}

#[test]
fn build_gate_agrees_with_validate_on_passing_and_failing_projects() {
    for (name, failing) in [("passing", false), ("failing", true)] {
        let dir = tempfile::tempdir().expect("tempdir");
        let design = if failing {
            failing_project()
        } else {
            direct_project(dir.path())
        };
        let validate = computwin()
            .args(["validate", design.to_str().unwrap()])
            .output()
            .expect("run computwin validate");
        let out_path = dir.path().join("out.graph");
        let built = build(&design, &out_path);
        assert_eq!(
            validate.status.success(),
            built.status.success(),
            "{name}: build gate must agree with validate's verdict"
        );
        assert_eq!(
            validate.status.success(),
            out_path.exists(),
            "{name}: the graph artifact's existence must match validate's verdict"
        );
        assert_eq!(validate.status.success(), !failing, "{name}");
    }
}

#[test]
fn build_rejects_existing_unowned_output_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let design = direct_project(dir.path());
    let out_path = dir.path().join("out.graph");
    let sentinel = out_path.join("operator-owned/keep.txt");
    std::fs::create_dir_all(sentinel.parent().expect("sentinel parent"))
        .expect("create unowned output directory");
    std::fs::write(&sentinel, b"do not replace\n").expect("write operator-owned sentinel");

    let out = build(&design, &out_path);
    assert!(
        !out.status.success(),
        "publication must not replace an unowned directory\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("valid CompuTwin graph"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read(&sentinel).expect("read retained operator-owned sentinel"),
        b"do not replace\n",
        "rejection must preserve the existing directory"
    );
}

#[test]
fn current_graph_format_can_be_replaced_without_rejecting_owned_plane_ordinals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let design = direct_project(dir.path());
    let out_path = dir.path().join("out.graph");

    // Seed the former graph format directly, including its owned plane ordinal table.
    let (_tmp_archive, _seal, stored) = crate::common::build_physical_archive(&design);
    let fabric = stored.fabric().unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    let (graph, owned) =
        fabric_verify::generators::build_graph_from_def_with_scope(&fabric, scope).unwrap();
    drop(graph);
    std::fs::rename(owned.path(), &out_path).unwrap();
    assert!(
        out_path
            .join("identity/logical_plane_ordinals.bin")
            .is_file(),
        "the regression must exercise the current graph format"
    );

    let replaced = build(&design, &out_path);
    assert!(
        replaced.status.success(),
        "a graph containing only current owned files must be replaceable\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&replaced.stdout),
        String::from_utf8_lossy(&replaced.stderr)
    );
}

#[test]
fn build_rejects_valid_graph_mixed_with_unowned_entry() {
    let dir = tempfile::tempdir().expect("tempdir");
    let design = direct_project(dir.path());
    let out_path = dir.path().join("out.graph");
    let seeded = build(&design, &out_path);
    assert!(
        seeded.status.success(),
        "failed to seed valid graph\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&seeded.stdout),
        String::from_utf8_lossy(&seeded.stderr)
    );
    let sentinel = out_path.join("operator-owned/keep.txt");
    std::fs::create_dir_all(sentinel.parent().expect("sentinel parent"))
        .expect("create unowned mixed entry");
    std::fs::write(&sentinel, b"do not replace\n").expect("write unowned mixed entry");

    let out = build(&design, &out_path);
    assert!(
        !out.status.success(),
        "publication must not replace a graph mixed with unowned entries\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("unrecognized entry"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read(&sentinel).expect("read retained unowned mixed entry"),
        b"do not replace\n",
        "rejection must preserve the complete mixed graph directory"
    );
}

#[test]
fn build_rejects_current_working_directory_as_output() {
    let dir = tempfile::tempdir().expect("tempdir");
    let design = direct_project(dir.path());
    let work = dir.path().join("work");
    let sentinel = work.join("keep.txt");
    std::fs::create_dir_all(&work).expect("create child working directory");
    std::fs::write(&sentinel, b"do not replace\n").expect("write working-directory sentinel");

    let out = computwin()
        .current_dir(&work)
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&work)
        .output()
        .expect("run build with current directory as output");
    assert!(
        !out.status.success(),
        "publication must reject a broad graph target\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("broad graph output target"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read(&sentinel).expect("read retained working-directory sentinel"),
        b"do not replace\n",
        "rejection must preserve the current working directory"
    );
}

#[cfg(unix)]
#[test]
fn build_rejects_symlinked_output_root_with_trailing_separator() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().expect("tempdir");
    let design = direct_project(dir.path());
    let outside = dir.path().join("outside");
    let outside_sentinel = outside.join("keep");
    let output_link = dir.path().join("out.graph");
    std::fs::create_dir_all(&outside_sentinel).expect("create outside sentinel");
    symlink(&outside, &output_link).expect("install hostile graph-output symlink");

    let out = build(&design, &with_trailing_separator(&output_link));
    assert!(
        !out.status.success(),
        "publication must reject the ambiguous output root\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("may not be a symlink"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(outside_sentinel.is_dir(), "outside sentinel was deleted");
    assert!(
        output_link
            .symlink_metadata()
            .expect("retained output symlink")
            .file_type()
            .is_symlink(),
        "rejection must not replace the caller's symlink"
    );
    assert_eq!(
        std::fs::read_dir(&outside)
            .expect("read outside target")
            .count(),
        1,
        "no graph payload may be published through the symlink"
    );
}

#[test]
fn skip_validation_and_mate_key_debug_flags_are_not_offered() {
    let dir = tempfile::tempdir().expect("tempdir");
    let design = direct_project(dir.path());
    let out_path = dir.path().join("out.graph");
    for flag in ["--skip-validation", "--debug-mate-keys"] {
        let out = computwin()
            .arg("build")
            .arg(&design)
            .arg(flag)
            .arg("-o")
            .arg(&out_path)
            .output()
            .expect("run build with a removed flag");
        assert!(!out.status.success(), "{flag} must be rejected");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unexpected argument"),
            "{flag}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!out_path.exists());
    }
}

#[test]
fn authority_sensitive_commands_expose_require_checked_in_help() {
    for command in [
        "validate",
        "build",
        "design",
        "artifacts",
        "costed-bom",
        "apply",
        "render-artifacts",
    ] {
        let out = computwin()
            .args([command, "--help"])
            .output()
            .unwrap_or_else(|error| panic!("run {command} help: {error}"));
        assert!(out.status.success(), "{command} --help failed");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("--require-checked"),
            "{command} help omitted the authority policy"
        );
    }
}

#[test]
fn removed_commands_are_not_offered() {
    for command in [
        "generate",
        "materialize",
        "expand-intent",
        "expand-structure",
        "import-fields",
        "infer",
        "cable-requirements",
        "reference-evidence",
        "explore",
        "watch",
        "notify",
    ] {
        let out = computwin()
            .arg(command)
            .output()
            .expect("run removed command");
        assert!(!out.status.success(), "{command} must be rejected");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unrecognized subcommand"),
            "{command}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn import_requires_a_design_and_a_provider_or_inventory() {
    let result = computwin().arg("import").output().unwrap();
    assert!(!result.status.success());
    let diagnostic = String::from_utf8_lossy(&result.stderr);
    for option in ["--design", "--plugin", "--from-inventory"] {
        assert!(diagnostic.contains(option), "{diagnostic}");
    }
}

#[test]
fn non_native_inputs_fail_naming_the_native_inputs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let legacy = dir.path().join("legacy.intent.yaml");
    std::fs::write(&legacy, "version: \"2\"\n").expect("write legacy input");
    let graph = dir.path().join("out.graph");
    let workspace = dir.path().join("ws");
    let commands: [Vec<std::ffi::OsString>; 4] = [
        vec!["validate".into(), legacy.clone().into()],
        vec![
            "build".into(),
            legacy.clone().into(),
            "-o".into(),
            graph.clone().into(),
        ],
        vec![
            "design".into(),
            legacy.clone().into(),
            "-w".into(),
            workspace.clone().into(),
        ],
        vec!["inspect".into(), legacy.clone().into()],
    ];
    for args in commands {
        let out = computwin().args(&args).output().expect("run command");
        assert!(!out.status.success(), "{args:?} must reject a YAML input");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("design.v") && stderr.contains("design.json"),
            "{args:?} must name the native inputs: {stderr}"
        );
    }
    assert!(!graph.exists() && !workspace.exists());
}

#[test]
fn build_of_valid_example_publishes_the_sealed_normalized_model() {
    let dir = tempfile::tempdir().expect("tempdir");
    let design = workspace_root().join("examples/designs/minimal-leaf-spine/design.v");
    let out_path = dir.path().join("out.graph");
    let out = build(&design, &out_path);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "build of a valid design must succeed.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(out_path.exists(), "graph artifact must be written");
    assert!(!out_path.join("lower.receipt.json").exists());
    verify_published_model(&out_path);
    assert!(!out_path.join("system-model.json").exists());
    for artifact in [
        "system-model.json",
        "resolved-design.json",
        "validation-receipt.json",
        "source-intent.json",
        "fabric-def.json",
    ] {
        assert!(
            !out_path.join("trust").join(artifact).exists(),
            "native build must not persist trust/{artifact}"
        );
    }
}

#[cfg(unix)]
#[test]
fn build_supports_parent_directory_aliases_without_following_output_links() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let actual_parent = root.path().join("actual parent");
    std::fs::create_dir_all(actual_parent.join("nested")).unwrap();
    let alias = root.path().join("parent alias");
    symlink(&actual_parent, &alias).unwrap();
    let input = workspace_root().join("examples/designs/onboarding-checked-resolved/design.v");

    for relative in ["direct.graph", "nested/child.graph"] {
        let output = alias.join(relative);
        // Exercise both fresh publication and replacement through the alias.
        for _ in 0..2 {
            let built = build(&input, &output);
            assert!(
                built.status.success(),
                "build through parent alias failed:\n{}",
                String::from_utf8_lossy(&built.stderr)
            );
            let reopen = computwin().arg("validate").arg(&output).output().unwrap();
            assert!(
                reopen.status.success(),
                "reopen failed:\n{}",
                String::from_utf8_lossy(&reopen.stderr)
            );
            verify_published_model(&actual_parent.join(relative));
        }
    }

    let outside = root.path().join("operator data");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), b"keep this data").unwrap();
    let output_link = alias.join("linked.graph");
    symlink(&outside, &output_link).unwrap();
    let built = build(&input, &with_trailing_separator(&output_link));
    assert!(!built.status.success());
    assert!(String::from_utf8_lossy(&built.stderr).contains("may not be a symlink"));
    assert_eq!(
        std::fs::read(outside.join("keep.txt")).unwrap(),
        b"keep this data"
    );
    assert!(output_link
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(!outside.join("meta.json").exists());
}

#[test]
fn build_supports_an_output_name_in_the_current_directory() {
    let root = tempfile::tempdir().unwrap();
    let input = workspace_root().join("examples/designs/onboarding-checked-resolved/design.v");
    let built = computwin()
        .current_dir(root.path())
        .env("COMPUTWIN_LIB", workspace_root().join("lib"))
        .arg("build")
        .arg(&input)
        .args(["-o", "local.graph"])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "relative graph output failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    verify_published_model(&root.path().join("local.graph"));
}

fn verify_published_model(graph: &std::path::Path) -> fabric_engine::model_store::StoredModel {
    let seal = fabric_engine::model_store::Seal::from_json(
        &std::fs::read(graph.join(fabric_engine::model_store::SEAL_FILE)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        seal.model_format,
        fabric_model::format_id::SystemModelFormat::Physical
    );
    fabric_engine::model_store::read_sealed(
        &graph.join(fabric_engine::model_store::MODEL_FILE),
        &seal,
    )
    .unwrap()
}

/// The production build persists the identity tables under the lowering
/// receipt, a reopen accepts them, and a graph carrying them remains
/// replaceable by the next build.
#[test]
fn build_persists_identity_tables_and_can_be_replaced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let design = workspace_root().join("examples/designs/onboarding-checked-resolved/design.v");
    let out_path = dir.path().join("native.graph");
    for attempt in ["seed", "replace"] {
        let out = build(&design, &out_path);
        assert!(
            out.status.success(),
            "{attempt} build failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let published = verify_published_model(&out_path);
        let graph = published.graph;
        assert!(
            !graph.rows("tg_vertex").is_empty(),
            "{attempt}: missing graph vertices"
        );
        assert!(!out_path.join("identity").exists());
        assert!(!out_path.join("meta.json").exists());
    }

    let validate = computwin().arg("validate").arg(&out_path).output().unwrap();
    let stdout = String::from_utf8_lossy(&validate.stdout);
    assert!(
        validate.status.success() && stdout.contains("evidence_level=diagnostic_only"),
        "reopen must accept the persisted tables\nstdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&validate.stderr)
    );
}
