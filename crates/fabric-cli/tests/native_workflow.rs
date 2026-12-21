//! Native CLI acceptance: useful review exports, accurate design summaries and
//! actionable workspace errors without changing authority metadata.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/onboarding-checked-resolved/design.v")
        .canonicalize()
        .unwrap()
}

fn succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn design(workspace: &Path) -> Output {
    let output = cli()
        .arg("design")
        .arg(example())
        .arg("-w")
        .arg(workspace)
        .output()
        .unwrap();
    succeeded(&output);
    output
}

#[test]
fn legacy_workspace_replays_a_nonempty_transition_to_sealed_terms() {
    use fabric_reconcile::{delta::TopologyDelta, term_delta::structural_delta_of_terms};
    use fabric_workspace::timeline::{change, TimelineStore};
    use serde_json::{json, Value};
    use std::{collections::BTreeSet, fs};

    let tmp = tempfile::tempdir().unwrap();
    let example_root = example().parent().unwrap().to_path_buf();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(example_root.join("design.json")).unwrap()).unwrap();
    let sources = tmp.path().join("sources");
    fs::create_dir(&sources).unwrap();
    for field in ["sources", "specifications", "constraints"] {
        for file in manifest[field].as_array_mut().unwrap() {
            let input = example_root.join(file.as_str().unwrap());
            let name = input.file_name().unwrap();
            fs::copy(&input, sources.join(name)).unwrap();
            *file = json!(name.to_str().unwrap());
        }
    }
    let source = sources.join("design.json");
    let write_source = |manifest: &Value| fs::write(&source, manifest.to_string()).unwrap();
    let build_terms = |name, manifest: &Value| {
        write_source(manifest);
        let dir = tmp.path().join(name);
        succeeded(
            &cli()
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(&dir)
                .output()
                .unwrap(),
        );
        assert!(dir.join("model.sqlite").is_file());
        assert!(!dir.join("meta.json").exists());
        let (_, stored) = crate::common::verified_model(&dir);
        let fabric = stored.fabric().unwrap();
        (dir, stored, fabric)
    };
    let (two_first, two_stored, two_fabric) = build_terms("two-initial.graph", &manifest);
    manifest["parameters"]["COMPUTERS"] = json!(1);
    let (one_terms, one_stored, one_fabric) = build_terms("one-terms.graph", &manifest);
    let expected = structural_delta_of_terms(&one_stored.model, &two_stored.model);
    assert_eq!(expected.runs_added.len(), 2);
    assert_eq!(one_fabric.connections.len(), 2);
    assert_eq!(two_fabric.connections.len(), 4);

    manifest["parameters"]["COMPUTERS"] = json!(2);
    let (saved, _, _) = build_terms("two-terms.graph", &manifest);
    fs::remove_dir_all(sources).unwrap();

    let workspace = tmp.path().join("workspace");
    let command = |args: &[&str]| {
        let mut cmd = cli();
        cmd.args(args)
            .arg("-w")
            .arg(&workspace)
            .env("COMPUTWIN_YOSYS", "/unavailable/authoring-runtime");
        cmd
    };
    succeeded(&command(&["design"]).arg(&two_first).output().unwrap());
    succeeded(
        &command(&["change", "apply", "--message", "shrink to one computer"])
            .arg(&one_terms)
            .output()
            .unwrap(),
    );
    let store = TimelineStore::read_only(&workspace);
    let old = change::load_changes(&store).unwrap();
    assert_eq!(old.len(), 2);
    let index_path = workspace.join("timeline/index.jsonl");
    let prefix = fs::read(&index_path).unwrap();
    let original_bytes = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    let original_seal = fs::read(workspace.join("desired/trust/model.sqlite.json")).unwrap();
    let original_blobs: Vec<_> = old
        .iter()
        .flat_map(|event| {
            [
                &event.base_state,
                &event.result_state,
                &event.expected_delta.blob,
            ]
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|id| (id, store.get_blob(id).unwrap()))
        .collect();
    succeeded(&command(&["baseline", &old[0].id]).output().unwrap());

    let model_path = saved.join("model.sqlite");
    let exact_model = fs::read(&model_path).unwrap();
    let mut corrupt = exact_model.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&model_path, corrupt).unwrap();
    let rejected = command(&["design"]).arg(&saved).output().unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("integrity mismatch"));
    assert_eq!(fs::read(&index_path).unwrap(), prefix);
    fs::write(&model_path, &exact_model).unwrap();

    succeeded(&command(&["design"]).arg(&saved).output().unwrap());
    let events = change::load_changes(&store).unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[2].parent.as_deref(), Some(old[1].id.as_str()));
    assert_eq!(events[2].base_state, old[1].result_state);
    assert_eq!(
        change::load_expected_delta(&store, &events[2]).unwrap(),
        expected
    );
    assert_eq!(
        fs::read(workspace.join("desired/model.sqlite")).unwrap(),
        exact_model
    );
    assert!(fs::read(&index_path).unwrap().starts_with(&prefix));
    assert_eq!(store.refs().unwrap().get("baseline"), Some(&old[0].id));
    for (id, original) in original_blobs {
        assert_eq!(store.get_blob(id).unwrap(), original);
    }
    let delta = command(&[
        "delta",
        "--from",
        &old[1].id,
        "--to",
        &events[2].id,
        "--format",
        "json",
    ])
    .output()
    .unwrap();
    succeeded(&delta);
    assert_eq!(
        serde_json::from_slice::<TopologyDelta>(&delta.stdout)
            .unwrap()
            .structural,
        expected
    );

    succeeded(
        &command(&["change", "revert", &events[2].id])
            .output()
            .unwrap(),
    );
    let reverted = change::load_changes(&store).unwrap();
    assert_eq!(reverted.len(), 4);
    assert_eq!(reverted[3].result_state, old[1].result_state);
    let expected = structural_delta_of_terms(&two_stored.model, &one_stored.model);
    assert_eq!(
        change::load_expected_delta(&store, &reverted[3]).unwrap(),
        expected
    );
    assert_eq!(
        fs::read(workspace.join("desired/model.sqlite")).unwrap(),
        original_bytes
    );
    assert_eq!(
        fs::read(workspace.join("desired/trust/model.sqlite.json")).unwrap(),
        original_seal
    );
}

#[test]
fn default_artifacts_export_schedule_and_bom_without_loading_a_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("workspace");
    design(&workspace);
    std::fs::write(
        workspace.join("plans/plan_99999999T999999_999999999Z.json"),
        "not: [json",
    )
    .unwrap();

    let artifacts = tmp.path().join("review");
    let output = cli()
        .args(["artifacts", "-w"])
        .arg(&workspace)
        .arg("-o")
        .arg(&artifacts)
        .output()
        .unwrap();
    succeeded(&output);
    let mut files: Vec<_> = std::fs::read_dir(&artifacts)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            "authority.json",
            "bom.csv",
            "cable_schedule.csv",
            "computwin-artifact-set.v1.json",
            "validated_materialized_bom.csv",
            "validated_materialized_bom.receipt.json",
        ]
    );
    let bom = crate::common::csv_maps(&artifacts.join("bom.csv"));
    let leaves: u64 = bom
        .iter()
        .filter(|row| row["category"] == "switch" && row["role"] == "leaf")
        .map(|row| row["quantity"].parse::<u64>().unwrap())
        .sum();
    assert_eq!(leaves, 2, "{bom:?}");
    assert_eq!(
        crate::common::category_quantity(&bom, "compute"),
        2,
        "{bom:?}"
    );
    let schedule = std::fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    assert_eq!(schedule.lines().count(), 5, "{schedule}");
    let authority: serde_json::Value =
        serde_json::from_slice(&std::fs::read(artifacts.join("authority.json")).unwrap()).unwrap();
    assert_eq!(authority["evidence_level"], "diagnostic_only");
    assert!(String::from_utf8_lossy(&output.stdout).contains("diagnostic engineering review"));

    // Opting into work orders still reads and validates the plan. The simpler
    // default must not turn --all into silent suppression of corrupt state.
    let all_output = tmp.path().join("all");
    let output = cli()
        .args(["artifacts", "--all", "-w"])
        .arg(&workspace)
        .arg("-o")
        .arg(&all_output)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("reconciliation plan"));
    assert!(!all_output.exists());
}

#[test]
fn design_reports_physical_inventory_and_a_quoted_export_command() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("engineer's workspace $draft");
    let output = design(&workspace);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Vertices:"), "{stdout}");
    assert!(!stdout.contains("Edges:"), "{stdout}");
    let desired = workspace.join("desired");
    let model = desired.join("model.sqlite");
    assert!(
        stdout.contains(&format!("System model: {}", model.display())),
        "{stdout}"
    );
    assert!(model.is_file());
    assert!(desired.join("trust/model.sqlite.json").is_file());

    let reopened = cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("inspect")
        .arg(&desired)
        .output()
        .unwrap();
    succeeded(&reopened);
    let facts: serde_json::Value = serde_json::from_slice(&reopened.stdout).unwrap();
    assert_eq!(facts["evidence_level"], "diagnostic_only");
    assert_eq!(facts["inventory"]["computes"], 2);
    assert_eq!(facts["inventory"]["switches"], 3);
    assert_eq!(facts["inventory"]["cables"], 4);

    let next = stdout
        .lines()
        .find(|line| line.contains(" artifacts --workspace "))
        .expect("export command after saving a design")
        .trim();

    #[cfg(unix)]
    {
        // Execute the exact suggestion outside the checkout and without a
        // user-installed racktwin on PATH. Development builds may need their
        // solver directory restored after the macOS system shell strips DYLD_*.
        let mut script = String::new();
        if let Some(libraries) = std::env::var_os("DYLD_LIBRARY_PATH") {
            script.push_str(&format!(
                "export DYLD_LIBRARY_PATH='{}'\n",
                libraries.to_string_lossy().replace('\'', "'\"'\"'")
            ));
        }
        script.push_str(next);
        let outside = tmp.path().join("outside checkout");
        std::fs::create_dir(&outside).unwrap();
        let exported = Command::new("/bin/sh")
            .args(["-c", &script])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", tmp.path())
            .env(
                "COMPUTWIN_LIB",
                example().parent().unwrap().join("../../lib"),
            )
            .current_dir(&outside)
            .output()
            .unwrap();
        succeeded(&exported);
        assert!(workspace.join("artifacts/cable_schedule.csv").is_file());
        assert!(workspace.join("artifacts/bom.csv").is_file());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }
}

#[test]
fn missing_workspace_explains_how_to_create_it() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("missing workspace");
    let output = cli()
        .args(["artifacts", "-w"])
        .arg(&workspace)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(" design path/to/design.v"), "{stderr}");
    assert!(
        stderr.contains(&workspace.display().to_string()),
        "{stderr}"
    );
}

#[test]
fn empty_workspace_diagnostics_name_current_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let workspace = tmp.path().join("workspace");
    fabric_workspace::Workspace::create(&workspace, "empty").unwrap();
    for (args, expected) in [
        (vec!["artifacts", "-w"], "computwin design"),
        (vec!["capture", "--observed", "-w"], "computwin gather"),
    ] {
        let output = cli().args(args).arg(&workspace).output().unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{stderr}");
    }
}

#[test]
fn checked_source_validation_matches_the_saved_board_without_lowering_graphir() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/board-pads/design.v");
    let temp = tempfile::tempdir().unwrap();
    let graph = temp.path().join("board.graph");
    let validate = |input: &Path| {
        let mut command = cli();
        command
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .arg("validate")
            .arg(input)
            .args(["--require-checked", "--format", "json"]);
        command
    };
    let built = cli()
        .arg("build")
        .arg(&source)
        .arg("--require-checked")
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    succeeded(&built);
    assert!(graph.join("model.sqlite").is_file());
    assert!(!graph.join("meta.json").exists());
    let saved = validate(&graph)
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .output()
        .unwrap();
    succeeded(&saved);
    let admitted = validate(&graph)
        .arg("--sources")
        .arg(&source)
        .output()
        .unwrap();
    succeeded(&admitted);
    let authored = validate(&source).output().unwrap();
    succeeded(&authored);
    let saved: serde_json::Value = serde_json::from_slice(&saved.stdout).unwrap();
    let report: serde_json::Value = serde_json::from_slice(&authored.stdout).unwrap();
    assert_eq!(report["authority"]["evidence_level"], "checked");
    assert_eq!(report["passed"], true);
    let admitted: serde_json::Value = serde_json::from_slice(&admitted.stdout).unwrap();
    assert_eq!(report["checks"], saved["checks"]);
    assert_eq!(report["checks"], admitted["checks"]);
    let timings = String::from_utf8_lossy(&authored.stderr);
    assert!(
        timings.contains("stage_timing validate_verify_model "),
        "{timings}"
    );
    assert!(
        !timings
            .lines()
            .any(|line| line.starts_with("stage_timing flat_view ")
                || line.starts_with("stage_timing validate_flat_view ")),
        "{timings}"
    );
}

#[test]
fn checked_source_keeps_the_graph_only_opt_in_check() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/board-pads/design.v");
    let name = "graph.fabric_only_n_minus_1_resilience";
    let output = cli()
        .arg("validate")
        .arg(source)
        .args(["--require-checked", "--format", "json", "--checks", name])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["checks"][0]["check_name"], name);
    assert_eq!(report["checks"][0]["passed"], false);
}

#[test]
fn a_sealed_trace_lists_only_the_segments_of_its_selected_lane() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/lane-shuffle-two-stage/design.v");
    let temp = tempfile::tempdir().unwrap();
    let built = temp.path().join("built.graph");
    let output = cli()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&built)
        .output()
        .unwrap();
    succeeded(&output);
    let saved = temp.path().join("saved.graph");
    std::fs::create_dir_all(saved.join("trust")).unwrap();
    for name in ["model.sqlite", "trust/model.sqlite.json"] {
        std::fs::rename(built.join(name), saved.join(name)).unwrap();
    }
    let near_host = "plane/leaves[0]/hosts[0]/node/nic0";
    let far_host = "plane/leaves[0]/hosts[1]/node/nic0";
    let spine = "plane/halls[0]/spines[0]/spine/p0";
    let trace = |input: &Path, from: &str, to: &str| {
        let output = cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .arg("trace")
            .arg(input)
            .args(["--from", from, "--to", to, "--verbose"])
            .output()
            .unwrap();
        succeeded(&output);
        if input == saved && to == far_host {
            let timings = String::from_utf8_lossy(&output.stderr);
            assert!(
                timings.contains("stage_timing trace_nearby_route "),
                "{timings}"
            );
        }
        String::from_utf8(output.stdout).unwrap()
    };
    let (physical, oracle) = crate::common::graph_of_saved_model(&saved);
    let graph_ir = trace(oracle.path(), near_host, spine);
    let term = trace(&saved, near_host, spine);
    assert!(graph_ir.contains("Cable length: 410 m"), "{graph_ir}");
    assert!(term.contains("Cable length: 410 m"), "{term}");

    fn cable_facts(report: &str) -> Vec<(&str, Vec<&str>, &str)> {
        report
            .lines()
            .filter_map(|line| {
                let (endpoints, cable) = line.trim().split_once(" cable=")?;
                let (names, facts) = cable.split_once(" medium=").unwrap();
                let mut names: Vec<_> = if let Some(unordered) = names.strip_suffix(" [unordered]")
                {
                    unordered.split(", ").collect()
                } else {
                    names.split(" -> ").collect()
                };
                names.sort_unstable();
                Some((endpoints, names, facts))
            })
            .collect()
    }
    assert_eq!(cable_facts(&term), cable_facts(&graph_ir));
    assert!(graph_ir.contains(" [unordered] medium=fiber"), "{graph_ir}");
    assert!(
        term.contains(concat!(
            "cable=plane/eor/slots[0]/patches[0]/patch",
            " -> plane/eor/slots[0]/trunks[0]/trunk",
            " -> plane/cassettes[0]/tray/slots[0]/fibers[0]/cable",
        )),
        "{term}"
    );

    let expected_order = [
        "plane/eor/slots[0]/patches[0]/patch",
        "plane/eor/slots[0]/trunks[0]/trunk",
        "plane/cassettes[0]/tray/slots[0]/fibers[0]/cable",
    ];
    let (_, saved_db) = fabric_engine::model_store::physical::open_archive(&saved).unwrap();
    let saved_fabric = fabric_engine::model_store::physical::load_for_graph(&saved_db)
        .unwrap()
        .fabric()
        .unwrap();
    let leaf_uplink = "plane/leaves[0]/leaf/u0_0";
    let selected_connection = saved_fabric
        .connections
        .iter()
        .find(|c| {
            (c.src_path.as_str(), c.dst_path.as_str()) == (leaf_uplink, spine)
                || (c.src_path.as_str(), c.dst_path.as_str()) == (spine, leaf_uplink)
        })
        .unwrap();
    assert_eq!(selected_connection.positions, 2);
    let mut flat_order: Vec<_> = selected_connection
        .segment_cable_ids
        .iter()
        .map(String::as_str)
        .collect();
    if selected_connection.src_path == spine {
        flat_order.reverse();
    }
    assert_eq!(flat_order, expected_order);

    let a = physical.vertex_by_path(leaf_uplink).unwrap().index();
    let b = physical.vertex_by_path(spine).unwrap().index();
    let strands: Vec<_> = physical
        .neighbors_with_edges(a)
        .filter_map(|(target, edge)| (target == b).then_some(edge))
        .collect();
    assert_eq!(strands.len(), 2);
    for (ordinal, &edge) in strands.iter().enumerate() {
        let attrs = physical.edge(edge).unwrap();
        let attrs = attrs.attrs_ref().unwrap();
        assert_eq!(usize::from(attrs.strand_index), ordinal);
        assert_eq!(attrs.status, fabric_graph::StrandStatus::Active);
    }
    for name in expected_order {
        let failure = physical.fail_connection_by_name(name).unwrap();
        assert!(
            strands.iter().all(|&edge| failure.is_edge_failed(edge)),
            "{name}"
        );
    }
    // GraphIR can select strand 1 if only strand 0 is disabled. The trace CLI only
    // accepts named cable failures, which remove both parallel strands.
    let strand_zero = physical.edge(strands[0]).unwrap().id();
    let one_strand_failed = physical.fail_edges([strand_zero]);
    let alternate =
        fabric_analysis::trace_between_paths(&physical, leaf_uplink, spine, &one_strand_failed)
            .unwrap();
    assert_eq!(alternate.segments.len(), 1);
    assert_eq!(alternate.segments[0].strand_index, Some(1));

    let sqlite_saved = saved.join("model.sqlite");
    let ordered = trace(&sqlite_saved, near_host, spine);
    assert!(
        ordered.contains(&format!(
            "cable={} medium=fiber",
            expected_order.join(" -> ")
        )),
        "{ordered}"
    );
    let reversed = trace(&sqlite_saved, spine, near_host);
    let reverse = expected_order
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" -> ");
    assert!(
        reversed.contains(&format!("cable={reverse} medium=fiber")),
        "{reversed}"
    );

    let reversed_saved = trace(&saved, spine, near_host);
    assert!(
        reversed_saved.contains(&format!("cable={reverse} medium=fiber strand=0")),
        "{reversed_saved}"
    );
    assert_eq!(cable_facts(&reversed_saved), cable_facts(&reversed));

    let direct = trace(oracle.path(), near_host, far_host);
    assert!(
        direct.contains("Logical hops: 4 (2 cable segments, 2 internal hops)"),
        "{direct}"
    );
    assert!(direct.contains("Cable length: 6 m"), "{direct}");
    let local = trace(&saved, near_host, far_host);
    assert_eq!(
        local.trim().lines().map(str::trim).collect::<Vec<_>>(),
        direct.trim().lines().map(str::trim).collect::<Vec<_>>(),
    );
}
