use fabric_engine::model_store::{self, Seal, MODEL_FILE, SEAL_FILE};
use serde_json::Value;
#[path = "support/binary_shuffle_project.rs"]
mod binary_shuffle_project;
use binary_shuffle_project::project;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
#[test]
fn sealed_binary_shuffle_reopens_and_preserves_both_orientations() {
    let source = project();
    let outputs = tempfile::tempdir().unwrap();
    let graph = outputs.path().join("binary.graph");
    let design = source
        .path()
        .join("examples/designs/binary-cable-shuffle/design.v");
    ok(cli().arg("validate").arg(&design).output().unwrap());
    ok(cli()
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let file = graph.join(MODEL_FILE);
    let seal_path = graph.join(SEAL_FILE);
    let model_bytes = fs::read(&file).unwrap();
    let seal_bytes = fs::read(&seal_path).unwrap();
    let seal = Seal::from_json(&seal_bytes).unwrap();
    let stored = model_store::read_sealed(&file, &seal).unwrap();
    let maps = stored.fabric().unwrap().binary_cable_position_maps;
    assert_eq!(maps.len(), 2);
    for name in ["z_forward", "a_reverse"] {
        let map = &maps[name];
        assert_eq!(map.schema_version, 1);
        assert_eq!(map.specification_id, "configured.binary-shuffle-part.v1");
        assert_eq!(map.specification_revision, "1");
        assert_eq!(map.connector_a.to_string(), format!("{name}/zeta"));
        assert_eq!(map.connector_b.to_string(), format!("{name}/alpha"));
        let lanes = |end| {
            (0..4)
                .map(|i| map.lane_from(end, i).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(lanes(&map.connector_a), [1, 2, 0, 3]);
        assert_eq!(lanes(&map.connector_b), [2, 0, 1, 3]);
    }

    drop(source);
    let saved = || {
        let mut command = cli();
        command.env("COMPUTWIN_YOSYS", "/disabled/elaborator");
        command
    };
    let inspect = ok(saved().arg("inspect").arg(&file).output().unwrap());
    let document: Value = serde_json::from_slice(&inspect).unwrap();
    assert_eq!(document["model_id"], seal.model_id);
    assert_eq!(document["evidence_level"], "diagnostic_only");
    ok(saved().arg("validate").arg(&graph).output().unwrap());
    let checked = saved()
        .args(["validate", "--require-checked"])
        .arg(&graph)
        .output()
        .unwrap();
    assert!(!checked.status.success());
    let checked_text = String::from_utf8_lossy(&checked.stderr);
    assert!(
        checked_text.contains("requires checked authority")
            && checked_text.contains("diagnostic_only"),
        "{checked_text}"
    );

    for (from, to, cable) in [
        ("left/l0", "right/l1", "z_forward"),
        ("left/m0", "right/m2", "a_reverse"),
    ] {
        let trace = ok(saved()
            .arg("trace")
            .arg(&graph)
            .args(["--from", from, "--to", to])
            .output()
            .unwrap());
        let trace = String::from_utf8_lossy(&trace);
        assert!(trace.contains("Logical hops: 1"), "{trace}");
        assert!(
            trace.contains(&format!("{from} -> {to}  cable={cable}")),
            "{trace}"
        );
    }
    for (from, to) in [("left/l0", "right/l0"), ("left/m0", "right/m0")] {
        let trace = ok(saved()
            .arg("trace")
            .arg(&graph)
            .args(["--from", from, "--to", to])
            .output()
            .unwrap());
        let trace = String::from_utf8_lossy(&trace);
        assert!(trace.contains("Logical hops: 3"), "{trace}");
    }

    for edit in [
        "json_set(value, '$.binary_map.specification_revision', '2')",
        "json_set(value, '$.binary_map.schema_version', 2)",
        "json_remove(value, '$.binary_map')",
    ] {
        let db = rusqlite::Connection::open(&file).unwrap();
        assert_eq!(
            db.execute(
                &format!("UPDATE physical_fact SET value = {edit} WHERE collection = 'cable_types' AND json_type(value, '$.binary_map') = 'object'"),
                [],
            )
            .unwrap(),
            1,
        );
        drop(db);
        let forged = model_store::physical::seal(&file).unwrap();
        fs::write(&seal_path, forged.to_json().unwrap()).unwrap();
        for (command, input) in [("inspect", &file), ("validate", &graph)] {
            let output = saved().arg(command).arg(input).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{edit} admitted by {command}");
            assert!(
                stderr.contains("differs from its bound cable map and connector specification"),
                "{edit}: {stderr}"
            );
        }
        fs::write(&file, &model_bytes).unwrap();
        fs::write(&seal_path, &seal_bytes).unwrap();
    }
    let authority_path = graph.join("trust/authority.json");
    let authority_bytes = fs::read(&authority_path).unwrap();
    let mut authority: Value = serde_json::from_slice(&authority_bytes).unwrap();
    authority["system_model_format"] = serde_json::json!("computwin.system-model.v1");
    fs::write(&authority_path, serde_json::to_vec(&authority).unwrap()).unwrap();
    let rejected = saved().arg("validate").arg(&graph).output().unwrap();
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        !rejected.status.success(),
        "legacy authority marker admitted"
    );
    assert!(
        stderr.contains("unknown variant `computwin.system-model.v1`"),
        "{stderr}"
    );
    let legacy_inspect = saved().arg("inspect").arg(&file).output().unwrap();
    assert!(!legacy_inspect.status.success());
    assert!(
        String::from_utf8_lossy(&legacy_inspect.stderr)
            .contains("unknown variant `computwin.system-model.v1`"),
        "{}",
        String::from_utf8_lossy(&legacy_inspect.stderr)
    );
    let mut forged_checked: Value = serde_json::from_slice(&authority_bytes).unwrap();
    forged_checked["evidence_level"] = serde_json::json!("checked");
    fs::write(
        &authority_path,
        serde_json::to_vec(&forged_checked).unwrap(),
    )
    .unwrap();
    let checked = saved().arg("inspect").arg(&file).output().unwrap();
    assert!(!checked.status.success());
    assert!(
        String::from_utf8_lossy(&checked.stderr).contains("native certificate did not re-derive"),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    fs::write(authority_path, authority_bytes).unwrap();
    ok(saved().arg("validate").arg(&graph).output().unwrap());
    fs::write(&file, model_bytes).unwrap();
    fs::write(&seal_path, seal_bytes).unwrap();
    assert_eq!(
        ok(saved().arg("inspect").arg(&file).output().unwrap()),
        inspect
    );
}

/// The workspace of a binary-cable-shuffle design.
fn shuffle_workspace(root: &Path) -> PathBuf {
    let source = project();
    let ws = root.join("ws");
    ok(cli()
        .arg("design")
        .arg(
            source
                .path()
                .join("examples/designs/binary-cable-shuffle/design.v"),
        )
        .arg("-w")
        .arg(&ws)
        .output()
        .unwrap());
    ws
}

/// RT-ARCH-771: render-artifacts and its dry-run fail the same way on mapped
/// binary cables, naming what is unsupported and what to run instead.
#[test]
fn render_artifacts_dry_run_matches_the_real_run_on_mapped_binary_cables() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = shuffle_workspace(tmp.path());
    let out = tmp.path().join("out");
    let stderr = |dry: bool| {
        let mut command = cli();
        command
            .arg("render-artifacts")
            .arg("-w")
            .arg(&ws)
            .arg("-o")
            .arg(&out);
        if dry {
            command.arg("--dry-run");
        }
        let output = command.output().unwrap();
        assert!(!output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find(|line| line.starts_with("Error: "))
            .unwrap_or_default()
            .to_owned()
    };
    let dry = stderr(true);
    let real = stderr(false);
    assert_eq!(dry, real);
    for needle in [
        "labels",
        "face sheets",
        "work orders",
        "--cable-schedule --bom",
    ] {
        assert!(real.contains(needle), "{needle}: {real}");
    }
    assert!(!out.exists(), "neither run creates the output directory");
}

/// RT-ARCH-771: a BOM-only or priced export of a design with mapped binary
/// cables uses the plain path, as costed-bom does.
#[test]
fn bom_only_artifacts_on_mapped_binary_cables_use_the_plain_path() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = shuffle_workspace(tmp.path());
    let out = tmp.path().join("out");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    ok(cli()
        .arg("artifacts")
        .arg("-w")
        .arg(&ws)
        .arg("-o")
        .arg(&out)
        .arg("--bom")
        .arg("--parts")
        .arg(root.join("examples/customer-evals/costed_bom_procurement/sample_prices.json"))
        .output()
        .unwrap());
    assert!(out.join("bom.csv").is_file());
    assert!(out.join("costed_bom.csv").is_file());
    assert!(!out.join("cable_schedule.csv").exists());
}

#[test]
fn detached_binary_shuffle_rederives_both_switch_removal_findings() {
    check_binary_switch_removals(project(), false);
}

#[test]
fn detached_binary_shuffle_rederives_a_mapped_lane_across_two_panels() {
    let staged = project();
    let fixture = crate::common::workspace_root().join("tests/fixtures/verilog/panel-breakout");
    let directory = staged.path().join("examples/designs/binary-cable-shuffle");
    for name in ["devices.json", "constraints.tcl"] {
        fs::copy(fixture.join(name), directory.join(name)).unwrap();
    }
    let ordinary = fs::read_to_string(fixture.join("design.v")).unwrap();
    let mapped = ordinary.replacen(
        "patch8 patch(.a(host[4*i +: 4]), .b(face[4*i +: 4]));",
        "binary_shuffle_part patch(.zeta(host[4*i +: 4]), .alpha(face[4*i +: 4]));",
        1,
    );
    assert_ne!(ordinary, mapped);
    fs::write(directory.join("design.v"), mapped).unwrap();
    let manifest = directory.join("design.json");
    let mut fields: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    fields["specifications"]
        .as_array_mut()
        .unwrap()
        .push("devices.json".into());
    fields["constraints"] = serde_json::json!(["constraints.tcl"]);
    fs::write(manifest, fields.to_string()).unwrap();
    check_binary_switch_removals(staged, true);
}

fn check_binary_switch_removals(source: tempfile::TempDir, panels: bool) {
    use fabric_validate::graph::{FabricOnlyNMinus1PerNicResilience, FabricOnlyNMinus1Resilience};
    use fabric_validate::{GraphCheck, GraphContext};
    use serde_json::json;

    let design = source
        .path()
        .join("examples/designs/binary-cable-shuffle/design.v");
    let output = tempfile::tempdir().unwrap();
    let archive = output.path().join("binary.graph");
    ok(cli()
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&archive)
        .output()
        .unwrap());
    let (seal, stored) = crate::common::verified_model(&archive);
    assert!(seal.graph.is_none());
    crate::common::assert_source_anchor_rebuilds(&design, &seal);
    let fabric = stored.fabric().unwrap();
    if panels {
        assert_eq!(fabric.connections.len(), 16);
        assert!(fabric
            .connections
            .iter()
            .all(|row| { row.positions == 2 && row.segment_cable_ids.len() == 3 }));
        assert!(
            fabric.connections.iter().any(|row| {
                let ends = [row.src_path.as_str(), row.dst_path.as_str()];
                ends.contains(&"SRC_RACK/sw/p0_0") && ends.contains(&"DST_RACK/node0/n0_1")
            }),
            "a mapped lane reaches the next remote NIC through both panels"
        );
    }
    let (flat, _files) = crate::common::flat_graph(&fabric);
    let context = GraphContext { graph: &flat };
    let expected = [
        FabricOnlyNMinus1Resilience.check(&context),
        FabricOnlyNMinus1PerNicResilience.check(&context),
    ];
    for finding in &expected {
        assert!(!finding.passed);
        let details = finding.details.as_ref().unwrap();
        let switches = if panels { 1 } else { 2 };
        assert_eq!(details["switches_tested"], switches);
        assert_eq!(details["failed_switches"], switches);
        assert_eq!(details["estimated_work"], if panels { 402 } else { 183 });
    }
    let checks = format!("{},{}", expected[1].check_name(), expected[0].check_name());
    let check = |input: &Path| {
        cli()
            .args(["validate", "--checks", &checks, "--format", "json"])
            .env("COMPUTWIN_YOSYS", "/disabled/elaborator")
            .arg(input)
            .output()
            .unwrap()
    };
    let oracle = json!(expected);
    let compare = |input: &Path, result: Output| {
        assert_eq!(result.status.code(), Some(1));
        let report: Value = serde_json::from_slice(&result.stdout).unwrap_or_else(|error| {
            panic!(
                "{input:?}: {error}; {}",
                String::from_utf8_lossy(&result.stderr)
            )
        });
        assert_eq!(report["checks"], oracle);
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    };
    let source_result = cli()
        .args(["validate", "--checks", &checks, "--format", "json"])
        .arg(&design)
        .output()
        .unwrap();
    source.close().unwrap();
    assert!(!design.exists());
    let files = [MODEL_FILE, SEAL_FILE, "trust/authority.json"]
        .map(|path| (archive.join(path), fs::read(archive.join(path)).unwrap()));
    for input in [&archive, &archive.join(MODEL_FILE)] {
        compare(input, check(input));
    }
    compare(&design, source_result);
    for (path, bytes) in files {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}
