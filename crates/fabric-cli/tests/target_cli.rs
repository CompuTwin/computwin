use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

/// A private per-process build (`model.sqlite` and `trust/model.sqlite.json`) of a committed
/// development-context Verilog design fixture.
fn fixture_copy(name: &str) -> PathBuf {
    static COPIES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = COPIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/development-context/designs")
        .join(name)
        .join("design.v");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("fixture-builds-{}", std::process::id()))
        .join(name);
    let model = dir.join("model.sqlite");
    if !model.exists() {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "failed to build fixture {name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    model
}

fn model() -> PathBuf {
    fixture_copy("scoped-entities")
}

/// The final stderr line of a failed `--json` target command: its
/// `computwin.target-error.v1` object.
fn target_error(output: &std::process::Output) -> Value {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr.lines().last().unwrap_or_default();
    let document: Value =
        serde_json::from_str(line).unwrap_or_else(|error| panic!("{error}: {stderr}"));
    assert_eq!(
        document["format"], "computwin.target-error.v1",
        "{document}"
    );
    document["error"].clone()
}

#[test]
fn programming_guide_reports_unknown_runtime_without_a_verified_contract() {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "guide"])
        .arg(model())
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let guide: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(guide["format"], "computwin.target-programming-guide.v1");
    assert_eq!(guide["version"], 1);
    assert_eq!(guide["runtime"]["state"], "unknown");
    assert!(guide["snapshot"]["fingerprint"].as_str().is_some());
    assert!(guide["hardware_groups"].as_array().is_some());
    assert!(guide["runtime"].get("build_command").is_none());
    assert!(guide["runtime"].get("run_command").is_none());
}

#[test]
fn programming_guide_rejects_a_runtime_contract_for_a_different_target() {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "guide"])
        .arg(model())
        .args(["--runtime-contract", "riscv-hall-life-v1", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("runtime contract does not match target"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    // RT-ARCH-771: a contract the target cannot satisfy, naming what is absent.
    let error = target_error(&output);
    assert_eq!(error["code"], "CONTRACT_UNSUPPORTED", "{error}");
    let message = error["message"].as_str().unwrap();
    for absent in [
        "riscv.mesh128.chip.v1",
        "configured.riscv-hall.leaf.v1",
        "configured.riscv-hall.spine.v1",
    ] {
        assert!(message.contains(absent), "{message}");
    }
}

#[test]
fn programming_guide_requires_contract_for_declared_cuts() {
    let directory = tempfile::tempdir().unwrap();
    let cuts = directory.path().join("cuts.json");
    std::fs::write(&cuts, b"[]").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "guide"])
        .arg(model())
        .arg("--declared-cuts")
        .arg(cuts)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr)
        .contains("declared cuts require a runtime contract"));
    assert!(output.stdout.is_empty());
    // RT-ARCH-771: the caller's own argument mistake.
    assert_eq!(target_error(&output)["code"], "INVALID_ARGUMENT");
}

/// RT-ARCH-771: a missing model file or a directory without a model names the
/// path it looked for.
#[test]
fn describe_missing_or_empty_model_names_the_path() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("absent-model.json");
    let empty = directory.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    for (input, named) in [
        (missing.clone(), missing.clone()),
        (empty.clone(), empty.join("model.sqlite")),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["target", "describe"])
            .arg(&input)
            .arg("--json")
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = target_error(&output);
        assert_eq!(error["code"], "SOURCE_NOT_FOUND", "{error}");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains(&named.display().to_string()),
            "{error}"
        );
    }
}

/// RT-ARCH-771: exporting onto an existing file names the path and leaves
/// the file unchanged.
#[test]
fn export_onto_an_existing_file_names_the_path() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("devices.jsonl");
    std::fs::write(&destination, b"keep").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "export"])
        .arg(model())
        .args(["--kind", "device", "--output"])
        .arg(&destination)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = target_error(&output);
    assert_eq!(error["code"], "INVALID_ARGUMENT", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains(&destination.display().to_string()),
        "{error}"
    );
    assert_eq!(std::fs::read(&destination).unwrap(), b"keep");
}

/// RT-ARCH-771: the session's export and evidence requests name an existing
/// output path the same way.
#[test]
fn session_export_onto_an_existing_file_names_the_path() {
    let directory = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(model())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    for (id, operation) in [(1, "export"), (2, "evidence")] {
        let destination = directory.path().join(format!("{operation}.jsonl"));
        std::fs::write(&destination, b"keep").unwrap();
        let mut arguments = json!({"output":destination});
        if operation == "export" {
            arguments["kinds"] = json!(["device"]);
        }
        writeln!(
            input,
            "{}",
            json!({"protocol_version":1,"id":id,"operation":operation,"arguments":arguments})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["status"], "error", "{response}");
        assert_eq!(response["error"]["code"], "INVALID_ARGUMENT", "{response}");
        assert!(
            response["error"]["message"]
                .as_str()
                .unwrap()
                .contains(&destination.display().to_string()),
            "{response}"
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"keep");
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn session_guide_rejects_a_runtime_contract_for_a_different_target() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(model())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    writeln!(input, "{}", json!({"protocol_version":1,"id":1,"operation":"guide","arguments":{"runtime_contract":"riscv-hall-life-v1"}})).unwrap();
    input.flush().unwrap();
    line.clear();
    output.read_line(&mut line).unwrap();
    let response: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(response["status"], "error");
    assert!(response["error"]["message"]
        .as_str()
        .unwrap()
        .contains("runtime contract does not match target"));
    assert_eq!(
        response["error"]["code"], "CONTRACT_UNSUPPORTED",
        "{response}"
    );
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn target_describe_and_session_work_without_mcp() {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "describe"])
        .arg(model())
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let description: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(description["status"], "ok");
    assert!(description["summary"]["devices"].as_u64().unwrap() > 0);
    assert_eq!(description["format"], "computwin.target-description.v1");
    assert_eq!(description["version"], 1);
    assert_eq!(description["query_contract_version"], 1);
    assert!(description.get("contract_version").is_none());
    assert_eq!(description["runtime"]["state"], "unknown");
    let groups = description["hardware_groups"]
        .as_array()
        .expect("programming facts");
    assert!(!groups.is_empty());
    assert!(groups
        .iter()
        .all(|group| group["count"].as_u64().unwrap() > 0
            && !group["example"]["source_refs"]
                .as_array()
                .unwrap()
                .is_empty()));
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(model())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(ready["status"], "ready");
    assert_eq!(ready["target"]["contract_version"], 1);
    assert!(ready["target"].get("format").is_none());
    assert!(ready["target"].get("hardware_groups").is_none());
    let evidence_directory = tempfile::tempdir().unwrap();
    let evidence_path = evidence_directory.path().join("description-evidence.json");
    writeln!(input, "{}", json!({"protocol_version":1,"id":99,"operation":"evidence", "arguments":{"output":evidence_path}})).unwrap();
    input.flush().unwrap();
    line.clear();
    output.read_line(&mut line).unwrap();
    let evidence_reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(evidence_reply["status"], "ok", "{evidence_reply}");
    let evidence_receipt = &evidence_reply["result"]["receipt"];
    assert_eq!(evidence_receipt["format"], "computwin.target-evidence.v1");
    assert_eq!(evidence_receipt["version"], 1);
    let evidence_bytes = std::fs::read(&evidence_path).unwrap();
    assert_eq!(evidence_receipt["bytes"], evidence_bytes.len());
    assert_eq!(
        evidence_receipt["sha256"],
        format!(
            "sha256:{:x}",
            <sha2::Sha256 as sha2::Digest>::digest(&evidence_bytes)
        )
    );
    assert!(
        evidence_bytes.starts_with(b"SQLite format 3\0"),
        "expected SQLite evidence artifact"
    );
    assert_eq!(evidence_bytes, std::fs::read(model()).unwrap());
    for id in 1..=2 {
        writeln!(
            input,
            "{}",
            json!({"protocol_version":1,"id":id,"operation":"describe"})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], id);
        assert_eq!(response["status"], "ok");
        assert_eq!(response["result"]["snapshot"], ready["target"]["snapshot"]);
        assert_eq!(
            response["result"]["format"],
            "computwin.target-description.v1"
        );
        assert_eq!(response["result"]["version"], 1);
        assert_eq!(response["result"]["query_contract_version"], 1);
        assert!(response["result"].get("contract_version").is_none());
        let actual_groups = response["result"]["hardware_groups"].clone();
        let expected_groups = description["hardware_groups"].clone();
        for group in actual_groups.as_array().unwrap() {
            let entity = &group["example"]["entity"];
            for reference in group["example"]["source_refs"].as_array().unwrap() {
                assert_eq!(reference["uri"], evidence_receipt["original_uri"]);
                assert_eq!(reference["sha256"], evidence_receipt["sha256"]);
                match entity["kind"].as_str().unwrap() {
                    "device" => {
                        let collection = reference["selector"]["collection"].as_str().unwrap();
                        assert!(
                            matches!(collection, "term.switches" | "term.computes"),
                            "unexpected device collection: {collection}"
                        );
                        assert_eq!(reference["selector"]["path"], entity["path"]);
                    }
                    "internal_component" => {
                        assert_eq!(
                            reference["selector"]["collection"],
                            "term.internal_topology.instances"
                        );
                        assert_eq!(reference["selector"]["path"], entity["owner_path"]);
                    }
                    kind => panic!("unexpected description example kind: {kind}"),
                }
            }
        }
        assert_eq!(actual_groups, expected_groups);
        assert_eq!(response["result"]["runtime"]["state"], "unknown");
    }
    writeln!(
        input,
        "{}",
        json!({"protocol_version":1,"id":3,"operation":"close"})
    )
    .unwrap();
    drop(input);
    line.clear();
    output.read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["status"],
        "ok"
    );
    assert!(child.wait().unwrap().success());
}

#[test]
fn frozen_target_session_identifies_mode_and_rejects_stale_after_verification() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("model.sqlite");
    std::fs::copy(model(), &source).unwrap();
    std::fs::create_dir(directory.path().join("trust")).unwrap();
    std::fs::copy(
        model().parent().unwrap().join("trust/model.sqlite.json"),
        directory.path().join("trust/model.sqlite.json"),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(&source)
        .arg("--frozen")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(ready["status"], "ready");
    assert_eq!(ready["snapshot_mode"], "frozen");
    let mut bytes = std::fs::read(&source).unwrap();
    bytes[5] ^= 1;
    std::fs::write(&source, bytes).unwrap();
    for (id, operation, expected) in [
        (1, "describe", "ok"),
        (2, "verify", "error"),
        (3, "describe", "error"),
        (4, "close", "ok"),
    ] {
        writeln!(
            input,
            "{}",
            json!({"protocol_version":1,"id":id,"operation":operation})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], id);
        assert_eq!(response["status"], expected);
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn frozen_target_session_guide_ignores_disk_mutations_until_verify() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("model.sqlite");
    std::fs::copy(model(), &source).unwrap();
    std::fs::create_dir(directory.path().join("trust")).unwrap();
    std::fs::copy(
        model().parent().unwrap().join("trust/model.sqlite.json"),
        directory.path().join("trust/model.sqlite.json"),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(&source)
        .arg("--frozen")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(ready["status"], "ready");
    assert_eq!(ready["snapshot_mode"], "frozen");

    let mut bytes = std::fs::read(&source).unwrap();
    bytes[5] ^= 1;
    std::fs::write(&source, bytes).unwrap();

    let send = |input: &mut std::process::ChildStdin,
                output: &mut BufReader<std::process::ChildStdout>,
                request: Value|
     -> Value {
        writeln!(input, "{request}").unwrap();
        input.flush().unwrap();
        let mut resp = String::new();
        output.read_line(&mut resp).unwrap();
        serde_json::from_str(&resp).unwrap()
    };

    let guide = send(
        &mut input,
        &mut output,
        json!({
            "protocol_version": 1,
            "id": 1,
            "operation": "guide",
            "arguments": {"runtime_contract": "riscv-hall-life-v1"}
        }),
    );
    assert_eq!(guide["status"], "error", "{guide}");
    assert_eq!(guide["error"]["code"], "CONTRACT_UNSUPPORTED", "{guide}");

    let describe_ok = send(
        &mut input,
        &mut output,
        json!({"protocol_version": 1, "id": 2, "operation": "describe"}),
    );
    assert_eq!(describe_ok["status"], "ok", "{describe_ok}");

    let verify_err = send(
        &mut input,
        &mut output,
        json!({"protocol_version": 1, "id": 3, "operation": "verify"}),
    );
    assert_eq!(verify_err["status"], "error", "{verify_err}");
    assert_eq!(
        verify_err["error"]["code"], "STALE_SNAPSHOT",
        "{verify_err}"
    );
    assert!(
        verify_err["error"]["message"]
            .as_str()
            .unwrap()
            .contains("InputChanged"),
        "{verify_err}"
    );

    let describe_stale = send(
        &mut input,
        &mut output,
        json!({"protocol_version": 1, "id": 4, "operation": "describe"}),
    );
    assert_eq!(describe_stale["status"], "error", "{describe_stale}");
    assert_eq!(
        describe_stale["error"]["code"], "STALE_SNAPSHOT",
        "{describe_stale}"
    );

    let closed = send(
        &mut input,
        &mut output,
        json!({"protocol_version": 1, "id": 5, "operation": "close"}),
    );
    assert_eq!(closed["status"], "ok", "{closed}");
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn target_export_returns_receipt_and_durable_selected_records() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("devices.jsonl");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "export"])
        .arg(model())
        .args(["--kind", "device", "--output"])
        .arg(&destination)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["version"], 1);
    assert_eq!(receipt["format"], "computwin.target-export-jsonl.v1");
    assert_eq!(receipt["query_contract_version"], 1);
    assert_eq!(receipt["complete"], true);
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .any(|line| line == format!("target export_bytes={}", receipt["bytes"])),
        "missing completed export size: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let content = std::fs::read_to_string(&destination).unwrap();
    assert_eq!(receipt["bytes"], content.len());
    let rows: Vec<Value> = content
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| row["entity"]["kind"] == "device"));
}

#[test]
fn session_export_sizes_match_written_files_and_keep_stdout_compact() {
    use sha2::{Digest, Sha256};
    let directory = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(model())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["status"],
        "ready"
    );
    let mut diagnostics = Vec::new();
    for (id, operation) in [(1, "export"), (2, "evidence")] {
        let destination = directory.path().join(format!("{operation}.jsonl"));
        let mut arguments = json!({"output":destination});
        if operation == "export" {
            arguments["kinds"] = json!(["device"]);
        }
        writeln!(
            input,
            "{}",
            json!({"protocol_version":1,"id":id,
            "operation":operation,"arguments":arguments})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["status"], "ok", "{response}");
        let result = response["result"].as_object().unwrap();
        assert_eq!(
            result.len(),
            2,
            "bulk content leaked into reply: {response}"
        );
        let receipt = &result["receipt"];
        let bytes = std::fs::read(&destination).unwrap();
        assert_eq!(receipt["bytes"], bytes.len());
        let hash = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(
            receipt["sha256"],
            if operation == "evidence" {
                format!("sha256:{hash}")
            } else {
                hash
            }
        );
        if operation == "export" {
            let rows: Vec<Value> = std::str::from_utf8(&bytes)
                .unwrap()
                .lines()
                .map(|row| serde_json::from_str(row).unwrap())
                .collect();
            assert_eq!(rows.len(), 5);
            assert_eq!(receipt["records"], rows.len());
            assert!(rows.iter().all(|row| row["entity"]["kind"] == "device"));
        }
        diagnostics.push(format!("target {operation}_bytes={}", bytes.len()));
    }
    writeln!(
        input,
        "{}",
        json!({"protocol_version":1,"id":3,"operation":"close"})
    )
    .unwrap();
    drop(input);
    line.clear();
    output.read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["status"],
        "ok"
    );
    drop(output);
    let completed = child.wait_with_output().unwrap();
    assert!(completed.status.success());
    let stderr = String::from_utf8(completed.stderr).unwrap();
    for diagnostic in diagnostics {
        assert!(
            stderr.lines().any(|line| line == diagnostic),
            "missing {diagnostic}: {stderr}"
        );
    }
}

#[test]
fn target_exports_relations_as_program_data() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("relations.jsonl");
    let source = fixture_copy("explicit-relations");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "export"])
        .arg(source)
        .args(["--kind", "relation", "--output"])
        .arg(&destination)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows: Vec<Value> = std::fs::read_to_string(&destination)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(!rows.is_empty());
    assert_eq!(receipt["records"], rows.len());
    assert!(rows.iter().all(|row| row.get("evidence").is_some()));
}

#[test]
fn target_export_rejects_invalid_selection_corruption_and_existing_output() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("devices.jsonl");
    let cli = env!("CARGO_BIN_EXE_computwin");
    let invalid = Command::new(cli)
        .args(["target", "export"])
        .arg(model())
        .args(["--kind", "bogus", "--output"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(!output.exists());
    std::fs::write(&output, b"keep caller data").unwrap();
    let existing = Command::new(cli)
        .args(["target", "export"])
        .arg(model())
        .args(["--kind", "device", "--output"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(!existing.status.success());
    assert_eq!(std::fs::read(&output).unwrap(), b"keep caller data");
    let copy = directory.path().join("model");
    std::fs::create_dir_all(copy.join("trust")).unwrap();
    std::fs::copy(model(), copy.join("model.sqlite")).unwrap();
    std::fs::write(copy.join("trust/model.sqlite.json"), b"{}").unwrap();
    let corrupt_out = directory.path().join("corrupt.jsonl");
    let corrupt = Command::new(cli)
        .args(["target", "export"])
        .arg(copy.join("model.sqlite"))
        .args(["--kind", "device", "--output"])
        .arg(&corrupt_out)
        .output()
        .unwrap();
    assert!(!corrupt.status.success());
    assert!(!corrupt_out.exists());
}

#[test]
fn target_brief_reports_grouped_hardware_and_unknown_runtime() {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "brief"])
        .arg(model())
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let brief: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(brief["format"], "computwin.target-programming-brief.v1");
    assert_eq!(brief["runtime"]["state"], "unknown");
    assert!(!brief["hardware_groups"].as_array().unwrap().is_empty());
    assert!(brief["snapshot"]["fingerprint"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
}

#[cfg(unix)]
#[test]
fn target_brief_can_preserve_its_exact_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let evidence = directory.path().join("evidence.json");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "brief"])
        .arg(model())
        .arg("--json")
        .arg("--evidence-output")
        .arg(&evidence)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let brief: Value = serde_json::from_slice(&output.stdout).unwrap();
    let receipt = &brief["evidence"];
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .any(|line| line == format!("target evidence_bytes={}", receipt["bytes"])),
        "missing completed evidence size: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let group = brief["hardware_groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["entity_kind"] == "device")
        .unwrap();
    let reference = &group["example"]["source_refs"][0];
    assert_eq!(reference["uri"], receipt["original_uri"]);
    assert_eq!(reference["sha256"], receipt["sha256"]);
    let saved = std::fs::read(&evidence).unwrap();
    assert!(saved.starts_with(b"SQLite format 3\0"));
    assert_eq!(saved, std::fs::read(model()).unwrap());
    assert_eq!(
        reference["selector"]["path"],
        group["example"]["entity"]["path"]
    );
}

/// Every `uri` string anywhere in `value`.
fn uris(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, item) in map {
                match (key.as_str(), item) {
                    ("uri", Value::String(uri)) => out.push(uri.clone()),
                    _ => uris(item, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| uris(item, out)),
        _ => {}
    }
}

/// XIAO retest (w2): a one-shot `target query` or `target inspect` named
/// the session's materialized evidence under a temporary directory that is
/// deleted when the command exits. With `--evidence-output` the evidence is
/// published there and every reference names that copy or the model file,
/// so the reply's references outlive the command and repeat exactly.
#[cfg(unix)]
#[test]
fn one_shot_query_and_inspect_name_published_evidence() {
    use sha2::{Digest, Sha256};
    let directory = tempfile::tempdir().unwrap();
    let evidence = directory.path().join("evidence.json");
    let entity = json!({
        "kind": "internal_component",
        "owner_path": "rack/servers[0]/host",
        "component_id": "hardware/sockets[0]/socket/nic"
    });
    let commands: [Vec<String>; 2] = [
        vec![
            "query".into(),
            "--operation".into(),
            "list".into(),
            "--arguments".into(),
            json!({
                "owner_path": "rack/servers[0]/host",
                "kinds": ["internal_component"],
                "page_size": 200
            })
            .to_string(),
        ],
        vec!["inspect".into(), "--entity".into(), entity.to_string()],
    ];
    for command in commands {
        let mut replies = Vec::new();
        for _ in 0..2 {
            let _ = std::fs::remove_file(&evidence);
            let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
                .arg("target")
                .arg(&command[0])
                .arg(model())
                .args(&command[1..])
                .arg("--json")
                .arg("--evidence-output")
                .arg(&evidence)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{command:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let mut reply: Value = serde_json::from_slice(&output.stdout).unwrap();
            // Session and snapshot ids name the command's own session.
            for id in ["session_id", "snapshot_id"] {
                reply["snapshot"].as_object_mut().unwrap().remove(id);
            }
            replies.push(reply);
        }
        assert!(replies[0] == replies[1], "{command:?}: replies differ");
        let reply = replies.pop().unwrap();
        let published = format!("file://{}", evidence.canonicalize().unwrap().display());
        let model_uri = reply["source"]["uri"].as_str().unwrap().to_owned();
        let mut found = Vec::new();
        uris(&reply, &mut found);
        assert!(found.contains(&published), "{command:?}: {found:?}");
        for uri in &found {
            assert!(
                *uri == published || *uri == model_uri,
                "{command:?}: reference outlives nothing: {uri}"
            );
        }
        let bytes = std::fs::read(&evidence).unwrap();
        assert!(bytes.starts_with(b"SQLite format 3\0"), "{command:?}");
        assert_eq!(bytes, std::fs::read(model()).unwrap(), "{command:?}");
        let digest = format!("sha256:{:x}", Sha256::digest(&bytes));
        let mut references = Vec::new();
        fn collect<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
            match value {
                Value::Object(map) => {
                    if map.contains_key("selector") && map.contains_key("uri") {
                        out.push(value);
                    }
                    map.values().for_each(|item| collect(item, out));
                }
                Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
                _ => {}
            }
        }
        collect(&reply, &mut references);
        for reference in references.iter().filter(|r| r["uri"] == published) {
            assert_eq!(reference["sha256"], digest, "{command:?}");
        }
    }
}

/// XIAO w3: without `--evidence-output`, a one-shot read cited the session's
/// materialized evidence under a temporary directory the command deletes as
/// it exits. Every `uri` in a one-shot reply now names a file that still
/// exists; materialized references name the evidence by digest instead
/// (`"evidence": "materialized"`), and stderr says how to publish it.
#[test]
fn one_shot_reads_cite_only_files_that_outlive_the_command() {
    let entity = json!({
        "kind": "internal_component",
        "owner_path": "rack/servers[0]/host",
        "component_id": "hardware/sockets[0]/socket/nic"
    });
    let commands: [Vec<String>; 5] = [
        vec![
            "query".into(),
            "--operation".into(),
            "list".into(),
            "--arguments".into(),
            json!({
                "owner_path": "rack/servers[0]/host",
                "kinds": ["internal_component"],
                "page_size": 200
            })
            .to_string(),
        ],
        vec!["inspect".into(), "--entity".into(), entity.to_string()],
        vec!["describe".into()],
        vec!["brief".into()],
        vec!["guide".into()],
    ];
    for command in commands {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            // The note on unpublished evidence is a log line: `-v` prints it (RT-ARCH-808).
            .arg("-v")
            .arg("target")
            .arg(&command[0])
            .arg(model())
            .args(&command[1..])
            .arg("--json")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{command:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut found = Vec::new();
        uris(&reply, &mut found);
        assert!(!found.is_empty(), "{command:?}");
        for uri in &found {
            let path = uri.strip_prefix("file://").unwrap();
            assert!(
                std::path::Path::new(path).is_file(),
                "{command:?}: reference names a file deleted on exit: {uri}"
            );
        }
        let mut materialized = Vec::new();
        fn collect(value: &Value, out: &mut Vec<Value>) {
            match value {
                Value::Object(map) => {
                    if map.contains_key("selector") && !map.contains_key("uri") {
                        out.push(value.clone());
                    }
                    map.values().for_each(|item| collect(item, out));
                }
                Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
                _ => {}
            }
        }
        collect(&reply, &mut materialized);
        assert!(
            materialized.is_empty(),
            "{command:?}: sealed SQLite references cite model.sqlite directly"
        );
    }
}

#[test]
fn target_brief_does_not_overwrite_evidence_or_emit_a_successful_brief() {
    let directory = tempfile::tempdir().unwrap();
    let evidence = directory.path().join("evidence.json");
    std::fs::write(&evidence, b"existing evidence").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "brief"])
        .arg(model())
        .arg("--json")
        .arg("--evidence-output")
        .arg(&evidence)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(std::fs::read(evidence).unwrap(), b"existing evidence");
}

#[test]
fn one_shot_inspect_preserves_exact_identity_facts_unknowns_and_snapshot() {
    use sha2::{Digest, Sha256};
    let entity = json!({
        "kind": "internal_component",
        "owner_path": "rack/servers[0]/host",
        "component_id": "hardware/sockets[0]/socket/nic"
    });
    for as_json in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
        command
            .args(["target", "inspect"])
            .arg(model())
            .args(["--entity", &entity.to_string()]);
        if as_json {
            command.arg("--json");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if !as_json {
            // Without --json: the compact human form (RT-ARCH-808 trial 4, finding 11).
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.starts_with("internal_component  "), "{text}");
            for line in [
                "pcie_generation: 4",
                "pcie_lanes: 8",
                "capacity_bytes: unknown",
            ] {
                assert!(text.contains(line), "{line}: {text}");
            }
            assert!(!text.contains("source_refs"), "{text}");
            continue;
        }
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["contract_version"], 1);
        assert_eq!(reply["detail"]["entity"], entity);
        let properties = &reply["detail"]["properties"];
        assert_eq!(properties["pcie_generation"]["value"], 4);
        assert_eq!(properties["pcie_lanes"]["value"], 8);
        assert_eq!(properties["capacity_bytes"]["state"], "unknown");
        assert_eq!(
            reply["source"]["sha256"],
            format!(
                "sha256:{:x}",
                Sha256::digest(std::fs::read(model()).unwrap())
            )
        );
        assert!(reply["snapshot"]["fingerprint"]
            .as_str()
            .unwrap()
            .starts_with("sha256:"));
    }
}

#[test]
fn one_shot_queries_use_exact_engine_scopes_and_all_four_operations() {
    let entity = json!({
        "kind": "internal_component",
        "owner_path": "rack/servers[0]/host",
        "component_id": "hardware/sockets[0]/socket/nic"
    });
    for (operation, arguments) in [
        (
            "list",
            json!({
                "owner_path": "rack/servers[0]/host",
                "kinds": ["internal_component"],
                "page_size": 200
            }),
        ),
        ("inspect", json!({"entity":entity})),
        (
            "connections",
            json!({"entity":entity,"direction":"both","page_size":10}),
        ),
        ("dependencies", json!({"page_size":10})),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["target", "query"])
            .arg(model())
            .args([
                "--operation",
                operation,
                "--arguments",
                &arguments.to_string(),
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{operation}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["contract_version"], 1);
        assert_eq!(reply["status"], "ok");
        match operation {
            "list" => {
                assert_eq!(reply["total_count"], 125);
                assert_eq!(reply["returned_count"], 125);
                assert_eq!(reply["next_cursor"], Value::Null);
                let ids: Vec<_> = reply["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| item["entity"]["component_id"].as_str().unwrap())
                    .collect();
                assert!(ids.contains(&"hardware/sockets[0]/socket/nic"), "{ids:?}");
                assert!(reply["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|item| item["entity"]["owner_path"] == "rack/servers[0]/host"));
            }
            "inspect" => assert_eq!(reply["detail"]["entity"], entity),
            "connections" => {
                assert_eq!(reply["total_count"], 3);
                let kinds: Vec<_> = reply["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| item["kind"].as_str().unwrap())
                    .collect();
                assert!(kinds.contains(&"fabric_binding"), "{kinds:?}");
                assert!(kinds.contains(&"internal_link"), "{kinds:?}");
            }
            "dependencies" => assert_eq!(reply["total_count"], 3),
            _ => unreachable!(),
        }
    }
}

#[test]
fn one_shot_queries_reject_bad_contracts_selectors_and_foreign_context() {
    for (operation, arguments, diagnostic) in [
        (
            "inspect",
            r#"{"entity":{"kind":"device","path":"alpha"}}"#,
            "unknown projection entity",
        ),
        (
            "inspect",
            r#"{"entity":{"kind":"device","path":"alpha.host","extra":1}}"#,
            "schema:",
        ),
        ("list", r#"{"snapshot":{}}"#, "snapshot"),
        ("list", r#"{"contract_version":2}"#, "contract_version"),
        (
            "list",
            r#"{"cursor":"closed-session-token"}"#,
            "session-bound",
        ),
        ("list", r#"{"unknown":1}"#, "additional"),
        ("list", r#"{"page_size":1,"page_size":10}"#, "duplicate"),
        ("list", r#"{"page_size":0}"#, "schema:"),
        ("list", r#"[]"#, "object"),
        (
            "connections",
            r#"{"entity":{"kind":"device","path":"alpha.host"}}"#,
            "direction",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["target", "query"])
            .arg(model())
            .args(["--operation", operation, "--arguments", arguments, "--json"])
            .output()
            .unwrap();
        assert!(!output.status.success(), "accepted {operation} {arguments}");
        assert!(
            output.stdout.is_empty(),
            "partial success for {operation} {arguments}"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .to_lowercase()
                .contains(&diagnostic.to_lowercase()),
            "expected {diagnostic} for {arguments}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let duplicate_entity = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "inspect"])
        .arg(model())
        .args([
            "--entity",
            r#"{"kind":"device","path":"alpha.host","path":"alpha.host.shadow"}"#,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!duplicate_entity.status.success());
    assert!(duplicate_entity.stdout.is_empty());
    assert!(String::from_utf8_lossy(&duplicate_entity.stderr)
        .to_lowercase()
        .contains("duplicate"));
}

#[test]
fn one_shot_query_rejects_partial_pages_instead_of_publishing_dead_cursors() {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "query"])
        .arg(model())
        .args([
            "--operation",
            "list",
            "--arguments",
            r#"{"kinds":["device"],"page_size":1}"#,
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("target session"), "{error}");
    assert!(error.contains("page"), "{error}");
}

#[test]
fn typed_one_shot_errors_keep_stdout_empty_and_report_stable_codes() {
    for (operation, arguments, code) in [
        (
            "inspect",
            r#"{"entity":{"kind":"device","path":"absent"}}"#,
            "ENTITY_NOT_FOUND",
        ),
        ("list", r#"{"page_size":0}"#, "INVALID_ARGUMENT"),
        ("list", r#"{"cursor":"foreign"}"#, "INVALID_CURSOR"),
        (
            "list",
            r#"{"kinds":["device"],"page_size":1}"#,
            "CAPABILITY_UNSUPPORTED",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["target", "query"])
            .arg(model())
            .args(["--operation", operation, "--arguments", arguments, "--json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_str(
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap(),
        )
        .expect("missing structured target error");
        assert_eq!(error["format"], "computwin.target-error.v1");
        assert_eq!(error["version"], 1);
        assert_eq!(error["status"], "error");
        assert_eq!(error["error"]["code"], code);
        assert!(error["error"]["message"].as_str().unwrap().len() > 0);
    }
}

#[test]
fn session_protocol_v1_rejects_other_versions_and_reports_typed_request_errors() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(model())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(ready["protocol_version"], 1);
    for (id, version, operation, arguments, code) in [
        (1, 2, "describe", json!({}), "CONTRACT_UNSUPPORTED"),
        (15, 3, "describe", json!({}), "CONTRACT_UNSUPPORTED"),
        (17, 0, "describe", json!({}), "CONTRACT_UNSUPPORTED"),
        (
            2,
            1,
            "inspect",
            json!({"contract_version":1,"snapshot":ready["target"]["snapshot"],"entity":{"kind":"device","path":"absent"}}),
            "ENTITY_NOT_FOUND",
        ),
        (
            3,
            1,
            "list",
            json!({"contract_version":1,"snapshot":ready["target"]["snapshot"],"cursor":"foreign"}),
            "INVALID_CURSOR",
        ),
        (4, 1, "unknown", json!({}), "INVALID_ARGUMENT"),
        (
            14,
            1,
            "guide",
            json!({"runtime_contract":"unsupported"}),
            "CONTRACT_UNSUPPORTED",
        ),
        (7, 1, "inspect", json!({}), "INVALID_ARGUMENT"),
        (8, 1, "connections", json!({}), "INVALID_ARGUMENT"),
        (
            10,
            1,
            "list",
            json!({"contract_version":1,"snapshot":ready["target"]["snapshot"],"page_size":"bad"}),
            "INVALID_ARGUMENT",
        ),
        (
            11,
            1,
            "inspect",
            json!({"contract_version":1,"snapshot":ready["target"]["snapshot"],"entity":false}),
            "INVALID_ARGUMENT",
        ),
        (
            12,
            1,
            "connections",
            json!({"contract_version":1,"snapshot":ready["target"]["snapshot"],"entity":false}),
            "INVALID_ARGUMENT",
        ),
        (
            13,
            1,
            "dependencies",
            json!({"contract_version":1,"snapshot":ready["target"]["snapshot"],"page_size":false}),
            "INVALID_ARGUMENT",
        ),
        (
            16,
            1,
            "list",
            json!({"contract_version":2,"snapshot":ready["target"]["snapshot"],"page_size":1}),
            "INVALID_ARGUMENT",
        ),
    ] {
        writeln!(
            input,
            "{}",
            json!({"protocol_version":version,"id":id,"operation":operation,"arguments":arguments})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["protocol_version"], 1);
        assert_eq!(response["status"], "error");
        assert_eq!(response["error"]["code"], code, "{response}");
        if version != 1 {
            assert_eq!(
                response["error"]["message"],
                format!("unsupported target protocol format: found {version}, accepted 1"),
                "{response}"
            );
        }
    }
    writeln!(
        input,
        "{}",
        json!({"protocol_version":1,"id":5,"operation":"close"})
    )
    .unwrap();
    drop(input);
    line.clear();
    output.read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["status"],
        "ok"
    );
    assert!(child.wait().unwrap().success());
}

struct Session {
    child: std::process::Child,
    input: std::process::ChildStdin,
    output: BufReader<std::process::ChildStdout>,
    ready: Value,
}

impl Session {
    fn open() -> Self {
        Self::open_model(&model())
    }
    fn open_model(model_path: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["target", "session"])
            .arg(model_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let ready = serde_json::from_str(&line).unwrap();
        Self {
            child,
            input,
            output,
            ready,
        }
    }
    /// Send one raw protocol line and read its reply.
    fn send(&mut self, raw: &str) -> Value {
        writeln!(self.input, "{raw}").unwrap();
        self.input.flush().unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("no reply to {raw}: {line:?}"))
    }
    /// A query line whose arguments are `body` with the session's contract
    /// version and snapshot spliced in, keeping the raw tokens of `body`.
    fn query(&mut self, id: u64, operation: &str, body: &str) -> Value {
        let body = body.trim();
        let inner = body[1..body.len() - 1].trim();
        let extra = if inner.is_empty() {
            String::new()
        } else {
            format!(",{inner}")
        };
        let raw = format!(
            r#"{{"protocol_version":1,"id":{id},"operation":"{operation}","arguments":{{"contract_version":{},"snapshot":{}{extra}}}}}"#,
            fabric_dev_context::contract::CONTRACT_VERSION,
            self.ready["target"]["snapshot"]
        );
        self.send(&raw)
    }
    fn close(mut self) {
        let reply = self.send(r#"{"protocol_version":1,"id":"close","operation":"close"}"#);
        assert_eq!(reply["result"]["closed"], true, "{reply}");
        drop(self.input);
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn session_rejects_duplicate_envelope_and_argument_keys() {
    let mut session = Session::open();
    // Last-wins parsing used to answer id 4 with {"closed":true} and end the session.
    let reply = session.send(
        r#"{"protocol_version":1,"id":3,"id":4,"operation":"describe","operation":"close","arguments":{}}"#,
    );
    assert_eq!(reply["status"], "error", "{reply}");
    assert_eq!(reply["id"], Value::Null, "{reply}");
    assert_eq!(reply["error"]["code"], "INVALID_ARGUMENT", "{reply}");
    for raw in [
        r#"{"protocol_version":1,"id":5,"operation":"describe","arguments":{},"extra":true}"#,
        r#"{"protocol_version":1,"id":5,"operation":"describe","arguments":{}"#,
        r#"[]"#,
    ] {
        let reply = session.send(raw);
        assert_eq!(reply["id"], Value::Null, "{raw}: {reply}");
        assert_eq!(reply["error"]["code"], "INVALID_ARGUMENT", "{raw}: {reply}");
    }
    let reply =
        session.send(r#"{"protocol_version":1,"id":6,"operation":"describe","arguments":{}}"#);
    assert_eq!(reply["status"], "ok", "the session must stay open: {reply}");
    for (id, operation, body) in [
        (7, "list", r#"{"page_size":1,"page_size":100}"#),
        (8, "list", r#"{"kinds":["device"],"kinds":["panel"]}"#),
        (
            9,
            "inspect",
            r#"{"entity":{"kind":"device","path":"alpha.host","path":"absent"}}"#,
        ),
    ] {
        let reply = session.query(id, operation, body);
        assert_eq!(reply["status"], "error", "{body}: {reply}");
        assert_eq!(reply["id"], id, "{body}: {reply}");
        assert_eq!(
            reply["error"]["code"], "INVALID_ARGUMENT",
            "{body}: {reply}"
        );
    }
    for operation in ["describe", "brief", "verify"] {
        let raw = format!(
            r#"{{"protocol_version":1,"id":10,"operation":"{operation}","arguments":{{"a":1,"a":1}}}}"#
        );
        let reply = session.send(&raw);
        assert_eq!(reply["error"]["code"], "INVALID_ARGUMENT", "{raw}: {reply}");
    }
    let reply = session.send(
        r#"{"protocol_version":1,"id":11,"operation":"export","arguments":{"kinds":["device"],"kinds":["cable"],"output":"/nonexistent/x.jsonl"}}"#,
    );
    assert_eq!(reply["error"]["code"], "INVALID_ARGUMENT", "{reply}");
    session.close();
}

#[test]
fn query_arguments_decode_identically_on_one_shot_and_session() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/query-argument-decoding.json"
    ))
    .unwrap();
    // Build a two-device design so page_size=2 fits in one page for one-shot queries.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(scratch.path().join("libraries/devices")).unwrap();
    std::fs::copy(
        root.join("libraries/devices/fabric.v"),
        scratch.path().join("libraries/devices/fabric.v"),
    )
    .unwrap();
    std::fs::copy(
        root.join("specifications/illustrative.json"),
        scratch.path().join("illustrative.json"),
    )
    .unwrap();
    let design_v = scratch.path().join("design.v");
    std::fs::write(
        &design_v,
        "module design;\n    wire u0, u1;\n    rt_server host_a(.uplink(u0));\n    rt_server host_b(.uplink(u1));\nendmodule\n",
    )
    .unwrap();
    std::fs::write(
        scratch.path().join("design.json"),
        serde_json::to_vec_pretty(&json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v"],
            "library_dirs": ["libraries/devices"],
            "specifications": ["illustrative.json"],
            "constraints": [],
            "parameters": {},
            "parameter_domains": {},
            "objectives": []
        }))
        .unwrap(),
    )
    .unwrap();
    let built_dir = scratch.path().join("two.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(&design_v)
        .arg("-o")
        .arg(&built_dir)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let two_device_model = built_dir.join("model.sqlite");
    let mut session = Session::open_model(&two_device_model);
    for (id, case) in fixture["cases"].as_array().unwrap().iter().enumerate() {
        let body = case["arguments"].as_str().unwrap();
        let expect = &case["expect"];
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["target", "query"])
            .arg(&two_device_model)
            .args(["--operation", "list", "--arguments", body, "--json"])
            .output()
            .unwrap();
        let one_shot: Value = if output.status.success() {
            let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
            json!({"status":"ok","returned_count":reply["returned_count"]})
        } else {
            let line = String::from_utf8_lossy(&output.stderr);
            let error: Value = line
                .lines()
                .find_map(|line| serde_json::from_str(line).ok())
                .unwrap_or_else(|| panic!("{body}: {line}"));
            json!({"status":"error","code":error["error"]["code"]})
        };
        let reply = session.query(id as u64 + 100, "list", body);
        let in_session = if reply["status"] == "ok" {
            json!({"status":"ok","returned_count":reply["result"]["returned_count"]})
        } else {
            json!({"status":"error","code":reply["error"]["code"]})
        };
        assert_eq!(&one_shot, expect, "one-shot {}: {body}", case["name"]);
        assert_eq!(
            &in_session, expect,
            "session {}: {body}: {reply}",
            case["name"]
        );
    }
    session.close();
}

#[test]
fn unsupported_guide_contract_has_a_typed_error() {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "guide"])
        .arg(model())
        .args(["--runtime-contract", "unsupported", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_str(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(error["error"]["code"], "CONTRACT_UNSUPPORTED");
}

#[test]
fn readable_description_exposes_programming_facts_and_unknown_runtime() {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "describe"])
        .arg(model())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Runtime: unknown"), "{text}");
    // RT-ARCH-771: the readable form is a summary; the programming facts are
    // in the --json description it points to.
    assert!(text.contains("target describe --json"), "{text}");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "describe", "--json"])
        .arg(model())
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let facts: Value = serde_json::from_str(&text).unwrap();
    let facts = serde_json::to_string_pretty(&facts["hardware_groups"]).unwrap();
    assert!(facts.contains("\"generation\": 4"), "{facts}");
    assert!(facts.contains("\"lanes\": 8"), "{facts}");
    assert!(facts.contains("\"capacity_bytes\": null"), "{facts}");
    assert!(facts.contains("\"source_refs\""), "{facts}");
}

/// RT-ARCH-771: the readable describe is a compact summary (it printed every
/// programming fact: 667 lines for minimal-leaf-spine, 5,704 for
/// rack-to-chip), keeping the runtime state, per-group counts and the
/// stand-in and omission lines.
#[test]
fn readable_description_is_compact() {
    let directory = tempfile::tempdir().unwrap();
    let rack_to_chip = crate::common::build(directory.path(), "rack-to-chip");
    for target in [model(), rack_to_chip] {
        let describe = |json: bool| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
            command.args(["target", "describe"]).arg(&target);
            if json {
                command.arg("--json");
            }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let text = describe(false);
        assert!(
            text.lines().count() <= 40,
            "{} lines:\n{text}",
            text.lines().count()
        );
        assert!(text.contains("Runtime: unknown"), "{text}");
        // Both pointers are complete commands for this model.
        for command in ["target describe --json", "target guide"] {
            let pointer = format!("computwin {command} {}", target.display());
            assert!(text.contains(&pointer), "missing {pointer:?} in:\n{text}");
        }
        let description: Value = serde_json::from_str(&describe(true)).unwrap();
        for group in description["hardware_groups"].as_array().unwrap() {
            let line = format!(
                "{} {}",
                group["count"],
                group["entity_kind"].as_str().unwrap()
            );
            assert!(text.contains(&line), "missing {line:?} in:\n{text}");
        }
        for (key, heading) in [
            ("stand_ins", "Stand-ins (not known hardware facts):"),
            (
                "omissions",
                "Omitted parts (real hardware the model leaves out):",
            ),
        ] {
            if description.get(key).is_some() {
                assert!(text.contains(heading), "{key} lines missing:\n{text}");
            }
        }
    }
}

#[test]
fn target_queries_and_exports_serve_copper_on_plain_ports_banks() {
    // The XIAO shape: copper cables between plain `ports` banks and no internal
    // topology, so no fabric_link or NVLink bank exists. Connections and relation
    // export must still serve every cable as `copper`.
    let directory = tempfile::tempdir().unwrap();
    let graph = crate::common::build_with_specifications(
        directory.path(),
        "minimal-leaf-spine",
        |specification| {
            for component in specification["components"].as_array_mut().unwrap() {
                if let Some(cable) = component.get_mut("cable") {
                    cable["medium"] = json!("copper");
                    cable.as_object_mut().unwrap().remove("fiber_strands");
                }
            }
        },
    );
    let version = fabric_dev_context::contract::CONTRACT_VERSION;
    let arguments =
        json!({"entity":{"kind":"device","path":"leaf_a"},"direction":"both","page_size":500});
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "query"])
        .arg(&graph)
        .args([
            "--operation",
            "connections",
            "--arguments",
            &arguments.to_string(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["contract_version"], version);
    let items = reply["items"].as_array().unwrap();
    let cables: Vec<&Value> = items
        .iter()
        .filter(|item| item["kind"] == "physical_cable")
        .collect();
    assert!(!cables.is_empty(), "{reply}");
    for cable in cables {
        assert_eq!(cable["medium"], "copper", "{cable}");
        for end in ["connector_a", "connector_b"] {
            assert_eq!(cable[end]["port"]["bank"], "ports", "{cable}");
        }
    }
    let destination = directory.path().join("relations.jsonl");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "export"])
        .arg(&graph)
        .args(["--kind", "relation", "--output"])
        .arg(&destination)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows: Vec<Value> = std::fs::read_to_string(&destination)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let cables: Vec<&Value> = rows
        .iter()
        .filter(|row| row["kind"] == "physical_cable")
        .collect();
    assert_eq!(cables.len(), 16);
    assert!(cables.iter().all(|row| row["medium"] == "copper"));
    assert!(!rows.iter().any(|row| row["kind"] == "fabric_link"));
}

#[test]
fn target_queries_and_exports_serve_copper() {
    // C04's 64 copper NVLink cables must reach agents through connections and
    // relation export, as the contract medium `copper`.
    let directory = tempfile::tempdir().unwrap();
    let graph = crate::common::build(
        directory.path(),
        "../../tests/fixtures/verilog/progression/C04",
    );
    let version = fabric_dev_context::contract::CONTRACT_VERSION;
    for entity in [
        json!({"kind":"device","path":"DC/HALL/COMPUTE_ROW/COMPUTE_RACK0/node0"}),
        json!({"kind":"cable","id":"DC/HALL/COMPUTE_ROW/COMPUTE_RACK0/nv_0_0"}),
    ] {
        let arguments = json!({"entity":entity,"direction":"both","page_size":500});
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["target", "query"])
            .arg(&graph)
            .args([
                "--operation",
                "connections",
                "--arguments",
                &arguments.to_string(),
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{entity}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["contract_version"], version);
        assert_eq!(reply["status"], "ok");
        let items = reply["items"].as_array().unwrap();
        assert!(
            items
                .iter()
                .any(|item| item["kind"] == "physical_cable" && item["medium"] == "copper"),
            "{entity}: {reply}"
        );
    }
    let destination = directory.path().join("relations.jsonl");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "export"])
        .arg(&graph)
        .args(["--kind", "relation", "--output"])
        .arg(&destination)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["query_contract_version"], version);
    let rows: Vec<Value> = std::fs::read_to_string(&destination)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for kind in ["physical_cable", "fabric_link"] {
        assert_eq!(
            rows.iter()
                .filter(|row| row["kind"] == kind && row["medium"] == "copper")
                .count(),
            64,
            "{kind}"
        );
    }
}

/// RT-ARCH-765: describe, brief and session on a built graph carry the
/// accepted isolation findings and the power budgets, equal to validate's
/// JSON rows, and default describe prints them after the substitutes.
#[test]
fn target_surfaces_carry_isolation_findings_and_power_budgets() {
    let directory = tempfile::tempdir().unwrap();
    let design = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/warning-disclosures/design.json");
    let graph = directory.path().join("fixture.graph");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["build"])
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json_of = |args: &[&str], subject: &std::path::Path| -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(args)
            .arg(subject)
            .arg("--json")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let validated = {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("validate")
            .arg(&graph)
            .args(["--format", "json"])
            .output()
            .unwrap();
        let start = output.stdout.iter().position(|b| *b == b'{').unwrap();
        serde_json::from_slice::<Value>(&output.stdout[start..]).unwrap()
    };
    let model = graph.join(fabric_engine::model_store::MODEL_FILE);
    assert!(model.is_file());
    assert!(graph.join(fabric_engine::model_store::SEAL_FILE).is_file());
    assert!(!graph.join("system-model.json").exists());
    let check = |label: &str, document: &Value| {
        let findings = document["isolation_findings"]
            .as_array()
            .unwrap_or_else(|| panic!("{label}: {document}"));
        assert_eq!(findings.len(), 8, "{label}");
        assert_eq!(findings[0]["kind"], "shared_element", "{label}");
        assert_eq!(
            document["isolation_findings"], validated["isolation_findings"],
            "{label}"
        );
        assert_eq!(
            document["power_budgets"], validated["power_budgets"],
            "{label}"
        );
    };
    let description = json_of(&["target", "describe"], &model);
    assert_eq!(description["format"], "computwin.target-description.v1");
    assert_eq!(description["version"], 1);
    check("describe", &description);
    let brief = json_of(&["target", "brief"], &model);
    assert_eq!(brief["format"], "computwin.target-programming-brief.v1");
    assert_eq!(brief["version"], 1);
    check("brief", &brief);

    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(&model)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    for (id, operation) in [(1, "describe"), (2, "brief")] {
        writeln!(
            input,
            "{}",
            json!({"protocol_version":1,"id":id,"operation":operation})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["status"], "ok", "{response}");
        check(operation, &response["result"]);
    }
    drop(input);
    child.wait().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "describe"])
        .arg(&model)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    let power = stdout.find("Power budgets:").expect("power block");
    let isolation = stdout
        .find("Isolation findings (accepted with RT_CONTRACT_SEVERITY warning): 8")
        .expect("isolation block");
    assert!(power < isolation, "{stdout}");
    assert!(stdout.contains(
        "2200.00 kW of 2400.00 kW (91.7%, 200.00 kW headroom, configured)  above 80% of cap"
    ));
    if let Some(stand_ins) = stdout.find("Stand-ins") {
        assert!(stand_ins < power, "{stdout}");
    }
}

/// XIAO w2 (RT-ARCH-771): the target evidence names the same engine version
/// that `--version` prints (the release version in release builds).
///
/// Without `COMPUTWIN_RELEASE_VERSION` both are the crate version, so a
/// plain build cannot tell them apart; `make test-release-version` runs this
/// test with the variable set.
#[test]
fn target_engine_version_is_the_cli_version() {
    let version = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("--version")
        .output()
        .unwrap();
    let printed = String::from_utf8(version.stdout).unwrap();
    let printed = printed
        .trim()
        .strip_prefix("computwin ")
        .unwrap_or_else(|| panic!("{printed}"));
    let expected = option_env!("COMPUTWIN_RELEASE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    assert_eq!(printed, expected, "--version");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "describe"])
        .arg(model())
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let describe: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        describe["engine"]["version"], printed,
        "{}",
        describe["engine"]
    );
}
