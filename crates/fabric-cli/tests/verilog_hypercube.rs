use std::{fs, path::Path, process::Command};

fn public_stderr(bytes: Vec<u8>) -> String {
    let text = String::from_utf8(bytes).unwrap();
    // Verbose output also logs the runtime's bundled tree with a wall-clock timestamp.
    text.split_inclusive('\n')
        .filter(|line| !line.contains(" DEBUG computwin: bundled tree: "))
        .collect()
}

#[test]
fn detached_hypercube_trace_preserves_the_first_minimum_path() {
    let repo = crate::common::workspace_root();
    let source = tempfile::tempdir().unwrap();
    for inputs in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(repo.join(inputs), source.path().join(inputs)).unwrap();
    }
    let project = source.path().join("examples/designs/hypercube");
    fs::create_dir_all(&project).unwrap();
    for entry in fs::read_dir(repo.join("examples/designs/hypercube")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), project.join(entry.file_name())).unwrap();
        }
    }
    let input = project.join("design.json");
    let saved = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &input,
        saved.path(),
        Default::default(),
        false,
    )
    .unwrap();
    assert!(built.seal.graph.is_none());
    let (_, flat_dir) = crate::common::graph_of_saved_model(saved.path());
    source.close().unwrap();

    let left = "nodes[9]/router/p0";
    let right = "nodes[0]/router/p0";
    let first = "topology/genblk1/valid/nodes[1]/dimensions[3]/forward/cable";
    let second = "topology/genblk1/valid/nodes[8]/dimensions[0]/forward/cable";
    let opposite = "nodes[15]/router/p0";
    let opposite_first = "topology/genblk1/valid/nodes[13]/dimensions[1]/forward/cable";
    let opposite_next = "topology/genblk1/valid/nodes[11]/dimensions[2]/forward/cable";
    let opposite_other = "topology/genblk1/valid/nodes[14]/dimensions[0]/forward/cable";
    for policy in ["any", "valley-free"] {
        for (from, to, cut, cables, first_cable) in [
            (left, right, None, 2, Some(first)),
            (right, left, None, 2, None),
            (left, right, Some(first), 2, Some(second)),
            (left, right, Some(second), 2, Some(first)),
            (opposite, right, None, 4, Some(opposite_first)),
            (right, opposite, None, 4, None),
            (
                opposite,
                right,
                Some(opposite_first),
                4,
                Some(opposite_next),
            ),
            (
                opposite,
                right,
                Some(opposite_other),
                4,
                Some(opposite_first),
            ),
        ] {
            for verbose in [false, true] {
                let trace = |path: &Path| {
                    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
                    command
                        .env("COMPUTWIN_YOSYS", "/unavailable/authoring-runtime")
                        .env_remove("RUST_LOG");
                    command.arg("trace").arg(path).args([
                        "--from",
                        from,
                        "--to",
                        to,
                        "--routing",
                        policy,
                    ]);
                    if let Some(cut) = cut {
                        command.args(["--fail-cable", cut]);
                    }
                    if verbose {
                        command.arg("--verbose");
                    }
                    command.output().unwrap()
                };
                let expected = trace(flat_dir.path());
                let actual = trace(saved.path());
                let expected_text = String::from_utf8(expected.stdout).unwrap();
                let actual_text = String::from_utf8(actual.stdout).unwrap();
                assert!(
                    expected.status.success(),
                    "{}",
                    String::from_utf8_lossy(&expected.stderr)
                );
                let hops = cables * 3;
                let internal = cables * 2;
                assert!(expected_text.contains(&format!(
                    "Logical hops: {hops} ({cables} cable segments, {internal} internal hops)"
                )));
                assert!(expected_text.contains(&format!("Cable length: {internal} m")));
                if let Some(first_cable) = first_cable {
                    let (_, segments) = expected_text.split_once(" cable=").unwrap();
                    let (first, _) = segments.split_once(" medium=").unwrap();
                    assert_eq!(first, first_cable);
                }
                assert_eq!(actual.status, expected.status);
                assert_eq!(
                    public_stderr(actual.stderr),
                    public_stderr(expected.stderr),
                    "{from} -> {to}, {policy}, cut {cut:?}, verbose {verbose}"
                );
                assert_eq!(
                    actual_text, expected_text,
                    "{from} -> {to}, {policy}, cut {cut:?}, verbose {verbose}"
                );
            }
        }
    }
}
