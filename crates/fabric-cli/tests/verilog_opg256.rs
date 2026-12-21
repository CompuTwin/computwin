//! The OPG backend is usable; the shared frontend inventory remains incomplete.
use std::{fs, path::PathBuf, process::Command};
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
#[test]
fn opg_backend_is_source_free_and_shared_frontend_fails_coverage() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir(&source).unwrap();
    for file in [
        "design.v",
        "design.json",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(
            root().join("examples/designs/opg256-backend").join(file),
            source.join(file),
        )
        .unwrap();
    }
    let checked = cli()
        .arg("validate")
        .arg(source.join("design.v"))
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    assert!(String::from_utf8_lossy(&checked.stdout).contains("diagnostic_only"));
    let graph = dir.path().join("backend.graph");
    let built = cli()
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let (fabric, expected) = crate::common::inspect_sealed_fixture(&graph);
    let (anchored_seal, _) = crate::common::verified_model(&graph);
    crate::common::assert_source_anchor_rebuilds(&source.join("design.v"), &anchored_seal);
    assert_eq!(fabric["computes"].as_array().unwrap().len(), 32);
    let ports = fabric["computes"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|computer| computer["ports"].as_array().unwrap());
    assert_eq!(ports.clone().count(), 512);
    assert!(ports.into_iter().all(|port| port["direction"] == "Up"));
    fs::remove_dir_all(source).unwrap();
    let inspected = cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-elaborator")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&inspected.stdout).unwrap(),
        expected
    );
    let shared = root().join("examples/designs/opg256-shared-nics/design.v");
    for command in ["validate", "build"] {
        let mut invocation = cli();
        invocation.arg(command).arg(&shared);
        let rejected = dir.path().join("rejected.graph");
        if command == "build" {
            invocation.arg("-o").arg(&rejected);
        }
        let output = invocation.output().unwrap();
        assert!(!output.status.success());
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(text.contains("NicCoverage"), "{text}");
        assert!(
            text.contains("64 compute NICs not in any connection"),
            "{text}"
        );
        assert!(
            !rejected.exists(),
            "invalid shared inventory cannot publish a graph"
        );
    }
}
