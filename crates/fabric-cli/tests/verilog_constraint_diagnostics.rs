use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, process::Command};
#[test]
fn authoring_constraint_failure_has_versioned_typed_json_and_no_model() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let manifest_path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["constraints"] = json!(["requirements.tcl"]);
    fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let script="set_property RT_REQUIRE_MODE eth100 [get_nets left_end]\nset_property RT_REQUIRE_MODE eth200 [get_nets left_end]\n";
    fs::write(dir.path().join("requirements.tcl"), script).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(dir.path().join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let value: serde_json::Value = serde_json::from_slice(&result.stdout)
        .expect("authoring rejection must produce structured JSON, not only stderr text");
    assert_eq!(value["format"], "computwin.authoring-error.v1");
    assert_eq!(value["outcome"], "rejected");
    assert_eq!(value["class"], "infeasible");
    assert_eq!(value["authority"]["evidence_level"], "diagnostic_only");
    assert!(value.get("model").is_none());
    assert!(value.get("snapshot").is_none());
    let diagnostics = value["diagnostics"].as_array().unwrap();
    let conflict = diagnostics
        .iter()
        .find(|d| d["code"] == "conflicting_requirements")
        .unwrap();
    let clauses = conflict["obligations"].as_array().unwrap();
    assert_eq!(clauses.len(), 2);
    for (index, clause) in clauses.iter().enumerate() {
        assert_eq!(clause["target"], "left_end");
        assert_eq!(clause["kind"], "net");
        assert_eq!(clause["property"], "RT_REQUIRE_MODE");
        assert_eq!(
            clause["source_refs"][0]["document"]["sha256"],
            format!("{:x}", Sha256::digest(script.as_bytes()))
        );
        assert_eq!(clause["source_refs"][0]["line"], index + 1);
        assert!(clause["id"].as_str().unwrap().starts_with("sha256:"));
    }
    let graph = dir.path().join("rejected.graph");
    let build = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(dir.path().join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(!build.status.success());
    assert!(!graph.exists());
}

#[test]
fn native_hard_requirement_and_invalid_authoring_keep_distinct_typed_classes() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["requirements.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    for (script, class, code, clauses) in [
        (
            "set_property RT_REQUIRE_RATE_BPS 1 [get_nets left_end]\n",
            "infeasible",
            "hard_requirement",
            1,
        ),
        (
            "set_property RT_NOT_REGISTERED 1 [get_nets left_end]\n",
            "invalid_constraint",
            "invalid_constraint",
            0,
        ),
        (
            "return -code error -errorcode {RACKTWIN HARD_CONFLICT} forged\n",
            "invalid_constraint",
            "invalid_constraint",
            0,
        ),
    ] {
        fs::write(dir.path().join("requirements.tcl"), script).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("validate")
            .arg(dir.path().join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(!result.status.success());
        let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(value["class"], class, "{value}");
        let diagnostic = &value["diagnostics"][0];
        assert_eq!(diagnostic["code"], code);
        assert_eq!(diagnostic["obligations"].as_array().unwrap().len(), clauses);
        if clauses > 0 {
            let reference = &diagnostic["obligations"][0];
            assert_eq!(reference["target"], "left_end");
            assert_eq!(reference["property"], "RT_REQUIRE_RATE_BPS");
            assert_eq!(reference["source_refs"][0]["line"], 1);
            assert_eq!(
                reference["source_refs"][0]["document"]["sha256"],
                format!("{:x}", Sha256::digest(script))
            );
        }
        assert!(value.get("model").is_none() && value.get("snapshot").is_none());
    }
}

/// A copy of the direct fixture whose top declares an unused MANAGEMENT
/// parameter, with the given parameter domains.
fn direct_copy(domains: serde_json::Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let design_path = dir.path().join("design.v");
    let source = fs::read_to_string(&design_path).unwrap();
    fs::write(
        &design_path,
        source.replace(
            "module design;",
            "module design #(parameter MANAGEMENT = 0);",
        ),
    )
    .unwrap();
    let manifest_path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["parameter_domains"] = domains;
    fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    dir
}

/// A copy of the direct fixture whose cable terminals use connector `Osfp`
/// while the server ports accept `LcDuplex`: an untyped lowering error.
fn osfp_direct_copy(domains: serde_json::Value) -> tempfile::TempDir {
    let dir = direct_copy(domains);
    let specs_path = dir.path().join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
    let cable = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "example.fiber.v1")
        .unwrap();
    for terminal in cable["terminals"].as_array_mut().unwrap() {
        terminal["connector"] = json!("Osfp");
    }
    fs::write(&specs_path, serde_json::to_vec(&specs).unwrap()).unwrap();
    dir
}

fn validate(dir: &std::path::Path, json: bool) -> std::process::Output {
    validate_with_yosys(dir, json, None)
}

fn validate_with_yosys(
    dir: &std::path::Path,
    json: bool,
    yosys: Option<&std::path::Path>,
) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command.arg("validate").arg(dir.join("design.v"));
    if json {
        command.args(["--format", "json"]);
    }
    if let Some(yosys) = yosys {
        command
            .env("COMPUTWIN_FRONTEND", "yosys")
            .env("COMPUTWIN_YOSYS", yosys);
    }
    command.output().unwrap()
}

/// The first `Error: ` line of a text-mode failure.
fn text_root_cause(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    stderr
        .lines()
        .find_map(|line| line.strip_prefix("Error: "))
        .unwrap_or_else(|| panic!("no Error line in:\n{stderr}"))
        .to_owned()
}

/// RT-ARCH-771 (XIAO): the JSON authoring error leads with the same root
/// cause that text mode prints first; outer context comes after it.
#[test]
fn untyped_lowering_error_json_leads_with_the_root_cause() {
    let dir = osfp_direct_copy(json!({}));
    let text = validate(dir.path(), false);
    assert!(!text.status.success());
    let root = text_root_cause(&text);
    let result = validate(dir.path(), true);
    assert!(!result.status.success());
    let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["class"], "authoring_error");
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&root),
        "message must start with {root:?}: {message}"
    );
}

/// RT-ARCH-771 (XIAO): the JSON message names a search candidate only when a
/// search ran, and then as `NAME=value` after the root cause.
#[test]
fn untyped_lowering_error_names_a_search_candidate_only_under_a_domain() {
    let dir = osfp_direct_copy(json!({}));
    let value: serde_json::Value =
        serde_json::from_slice(&validate(dir.path(), true).stdout).unwrap();
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(!message.contains("candidate"), "{message}");

    let dir = osfp_direct_copy(json!({"MANAGEMENT": [0, 1]}));
    let text = validate(dir.path(), false);
    let root = text_root_cause(&text);
    let value: serde_json::Value =
        serde_json::from_slice(&validate(dir.path(), true).stdout).unwrap();
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(message.starts_with(&root), "{message}");
    assert!(
        message.contains("while lowering candidate MANAGEMENT=0"),
        "{message}"
    );
    assert!(!message.contains("Integer("), "{message}");
    assert!(!message.contains("{}"), "{message}");
}

#[cfg(unix)]
fn write_script(path: &std::path::Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The pinned Yosys the test environment resolves: COMPUTWIN_YOSYS, else the
/// first `yosys` on PATH.
#[cfg(unix)]
fn pinned_yosys() -> PathBuf {
    if let Some(path) = std::env::var_os("COMPUTWIN_YOSYS") {
        return PathBuf::from(path);
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join("yosys"))
        .find(|path| path.is_file())
        .expect("pinned yosys on PATH")
}

/// RT-ARCH-771 (XIAO): a non-pinned Yosys is an environment failure that
/// leads with the found and required versions and the install command, with
/// no candidate-search wording, with or without a search.
#[cfg(unix)]
#[test]
fn unpinned_elaborator_is_an_environment_error() {
    let tools = tempfile::tempdir().unwrap();
    let fake = tools.path().join("yosys");
    write_script(
        &fake,
        "#!/bin/sh\necho 'Yosys 0.70+post (git sha1 0c11ea0, clang 17)'\n",
    );
    for domains in [json!({}), json!({"MANAGEMENT": [0, 1]})] {
        let dir = direct_copy(domains.clone());
        let result = validate_with_yosys(dir.path(), true, Some(&fake));
        assert!(!result.status.success());
        let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(value["format"], "computwin.authoring-error.v1", "{value}");
        assert_eq!(value["class"], "environment_error", "{value}");
        assert_eq!(
            value["diagnostics"][0]["code"], "environment_error",
            "{value}"
        );
        let message = value["diagnostics"][0]["message"].as_str().unwrap();
        assert!(
            message.starts_with("unsupported elaborator version Yosys 0.70+post"),
            "{domains}: {message}"
        );
        assert!(message.contains("required Yosys 0.70"), "{message}");
        assert!(message.contains("tools/verilog/install.py"), "{message}");
        let text = validate_with_yosys(dir.path(), false, Some(&fake));
        let stderr = String::from_utf8_lossy(&text.stderr).into_owned();
        assert!(
            text_root_cause(&text).starts_with("unsupported elaborator version"),
            "{stderr}"
        );
        for output in [message, stderr.as_str()] {
            assert!(
                !output.contains("did not establish a candidate"),
                "{output}"
            );
            assert!(!output.contains("while elaborating candidate"), "{output}");
        }
    }
}

#[cfg(unix)]
#[test]
fn unsupported_tcl_is_an_environment_error_with_runtime_path() {
    let tools = tempfile::tempdir().unwrap();
    let fake = tools.path().join("tclsh");
    // The evaluator's unsupported-runtime response, before author code runs.
    write_script(
        &fake,
        "#!/bin/sh\nprintf '54434c5f554e535550504f52544544\\t382e362e3133\\n'\nexit 2\n",
    );
    let path = std::env::join_paths(std::iter::once(tools.path().to_path_buf()).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .unwrap();
    for domains in [json!({}), json!({"MANAGEMENT": [0, 1]})] {
        let dir = direct_copy(domains);
        let manifest_path = dir.path().join("design.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest["constraints"] = json!(["requirements.tcl"]);
        fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        fs::write(dir.path().join("requirements.tcl"), "set ready 1\n").unwrap();
        for format in ["text", "json"] {
            let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
                .env("PATH", &path)
                .env("COMPUTWIN_EXTERNAL_TCL", "1")
                .env("COMPUTWIN_YOSYS", pinned_yosys())
                .arg("validate")
                .arg(dir.path().join("design.v"))
                .args(["--format", format])
                .output()
                .unwrap();
            assert!(!result.status.success());
            let message = if format == "json" {
                let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
                assert_eq!(value["class"], "environment_error", "{value}");
                value["diagnostics"][0]["message"]
                    .as_str()
                    .unwrap()
                    .to_string()
            } else {
                text_root_cause(&result)
            };
            assert!(
                message.starts_with("unsupported Tcl runtime 8.6.13"),
                "{message}"
            );
            assert!(message.contains(fake.to_str().unwrap()), "{message}");
            assert!(message.contains("required Tcl 9.0.4"), "{message}");
            assert!(message.contains("DIR/bin on PATH"), "{message}");
            assert!(!message.contains("infeasible"), "{message}");
        }
    }
}

#[cfg(unix)]
#[test]
fn unavailable_tcl_is_an_environment_error_with_attempted_path() {
    let tools = tempfile::tempdir().unwrap();
    let fake = tools.path().join("tclsh");
    // An executable launcher whose interpreter is missing fails at spawn.
    write_script(&fake, "#!/no-such-computwin-test-interpreter\n");
    let path = std::env::join_paths(std::iter::once(tools.path().to_path_buf()).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .unwrap();
    let dir = direct_copy(json!({"MANAGEMENT": [0, 1]}));
    let manifest_path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["constraints"] = json!(["requirements.tcl"]);
    fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(dir.path().join("requirements.tcl"), "set ready 1\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .env("PATH", path)
        .env("COMPUTWIN_EXTERNAL_TCL", "1")
        .env("COMPUTWIN_YOSYS", pinned_yosys())
        .arg("validate")
        .arg(dir.path().join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["class"], "environment_error", "{value}");
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "cannot start Tcl interpreter at {}",
            fake.display()
        )),
        "{message}"
    );
    assert!(!message.contains("candidate"), "{message}");
}

/// RT-ARCH-771 (XIAO): a Yosys that cannot be started is an environment
/// failure whose first line names the executable and COMPUTWIN_YOSYS.
#[test]
fn missing_elaborator_names_its_path_and_variable() {
    let tools = tempfile::tempdir().unwrap();
    let missing = tools.path().join("no-such-yosys");
    let dir = direct_copy(json!({}));
    let result = validate_with_yosys(dir.path(), true, Some(&missing));
    let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["class"], "environment_error", "{value}");
    let expected = format!("cannot start elaborator at {}", missing.display());
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(message.starts_with(&expected), "{message}");
    assert!(message.contains("COMPUTWIN_YOSYS"), "{message}");
    let text = validate_with_yosys(dir.path(), false, Some(&missing));
    let root = text_root_cause(&text);
    assert!(root.starts_with(&expected), "{root}");
    assert!(root.contains("COMPUTWIN_YOSYS"), "{root}");
    assert!(
        !String::from_utf8_lossy(&text.stderr).contains("did not establish a candidate"),
        "{root}"
    );
}

/// RT-ARCH-771: the upfront version probe is bounded by the search's elapsed
/// budget, not only by the per-elaboration timeout, so a hung elaborator
/// stops a one-second search in about a second.
#[cfg(unix)]
#[test]
fn version_probe_is_bounded_by_the_search_budget() {
    let tools = tempfile::tempdir().unwrap();
    let hung = tools.path().join("yosys");
    write_script(&hung, "#!/bin/sh\nexec sleep 30\n");
    let dir = direct_copy(json!({"MANAGEMENT": [0, 1]}));
    let manifest_path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["resource_budgets"] = json!({"resolution_seconds": 1});
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let started = std::time::Instant::now();
    let result = validate_with_yosys(dir.path(), true, Some(&hung));
    let elapsed = started.elapsed();
    assert!(!result.status.success());
    let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["class"], "environment_error", "{value}");
    assert!(
        elapsed < std::time::Duration::from_secs(15),
        "a 1 s search waited {elapsed:?} for the probe"
    );
}

/// RT-ARCH-771: the elaborator version is probed once per search, not once
/// per candidate.
#[cfg(unix)]
#[test]
fn elaborator_version_is_probed_once_per_search() {
    let tools = tempfile::tempdir().unwrap();
    let counter = tools.path().join("probes");
    let wrapper = tools.path().join("yosys");
    let pinned = pinned_yosys().display().to_string().replace('\'', "'\\''");
    write_script(
        &wrapper,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = -V ]; then echo probe >> '{}'; fi\nexec '{pinned}' \"$@\"\n",
            counter.display()
        ),
    );
    let mut probes = Vec::new();
    for domain in [json!({"MANAGEMENT": [0]}), json!({"MANAGEMENT": [0, 1]})] {
        let _ = fs::remove_file(&counter);
        let dir = direct_copy(domain);
        let result = validate_with_yosys(dir.path(), false, Some(&wrapper));
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        probes.push(fs::read_to_string(&counter).unwrap().lines().count());
    }
    assert_eq!(probes[0], probes[1], "-V probes per search: {probes:?}");
}

/// RT-ARCH-771 (XIAO): a specification parse error names the manifest entry,
/// line and column in text and in JSON source_refs, and a missing entry is
/// reported by its path.
#[test]
fn specification_parse_error_names_its_manifest_entry() {
    let dir = direct_copy(json!({}));
    let specs_path = dir.path().join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&fs::read(&specs_path).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let index = components
        .iter()
        .position(|component| component["id"] == "example.fiber.v1")
        .unwrap();
    let mut cable = components.remove(index);
    cable["cable"]["medium"] = json!("backplane");
    fs::write(&specs_path, serde_json::to_vec_pretty(&specs).unwrap()).unwrap();
    let cables = serde_json::to_vec_pretty(
        &json!({"format": "computwin.specifications.v1", "components": [cable]}),
    )
    .unwrap();
    fs::write(dir.path().join("cables.json"), &cables).unwrap();
    let manifest_path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["specifications"] = json!(["devices.json", "cables.json"]);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let medium_line = String::from_utf8_lossy(&cables)
        .lines()
        .position(|line| line.contains("\"backplane\""))
        .unwrap()
        + 1;

    let text = validate(dir.path(), false);
    assert!(!text.status.success());
    let root = text_root_cause(&text);
    assert!(
        root.starts_with(&format!("cables.json:{medium_line}:")),
        "{root}"
    );
    assert!(root.contains("unknown variant `backplane`"), "{root}");
    assert!(root.contains("example.fiber.v1"), "{root}");

    let result = validate(dir.path(), true);
    let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["class"], "authoring_error", "{value}");
    assert_eq!(
        value["diagnostics"][0]["source_refs"][0],
        json!({
            "document": {"path": "cables.json", "sha256": format!("{:x}", Sha256::digest(&cables))},
            "line": medium_line
        }),
        "{value}"
    );

    manifest["specifications"] = json!(["devices.json", "missing.json"]);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let missing = validate(dir.path(), false);
    let root = text_root_cause(&missing);
    assert!(
        root.starts_with("missing declared input missing.json: "),
        "{root}"
    );
}

/// XIAO w2 (RT-ARCH-771): an infeasible search names each rejected candidate
/// as `NAME=value`, in text and in JSON; without a search it names none.
#[test]
fn infeasible_search_names_each_rejected_candidate() {
    let infeasible = |domains: serde_json::Value| {
        let dir = direct_copy(domains);
        let manifest_path = dir.path().join("design.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest["constraints"] = json!(["requirements.tcl"]);
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        fs::write(
            dir.path().join("requirements.tcl"),
            "set_property RT_REQUIRE_RATE_BPS 1 [get_nets left_end]\n",
        )
        .unwrap();
        dir
    };
    let dir = infeasible(json!({"MANAGEMENT": [0, 1]}));
    let root = text_root_cause(&validate(dir.path(), false));
    assert!(root.starts_with("infeasible: "), "{root}");
    assert!(root.contains("(candidate MANAGEMENT=0)"), "{root}");
    let value: serde_json::Value =
        serde_json::from_slice(&validate(dir.path(), true).stdout).unwrap();
    assert_eq!(value["class"], "infeasible", "{value}");
    let messages: Vec<&str> = value["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|diagnostic| diagnostic["message"].as_str().unwrap())
        .collect();
    assert_eq!(messages.len(), 2, "{value}");
    assert!(
        messages[0].ends_with(" (candidate MANAGEMENT=0)"),
        "{messages:?}"
    );
    assert!(
        messages[1].ends_with(" (candidate MANAGEMENT=1)"),
        "{messages:?}"
    );

    let dir = infeasible(json!({}));
    let root = text_root_cause(&validate(dir.path(), false));
    assert!(!root.contains("candidate"), "{root}");
    let value: serde_json::Value =
        serde_json::from_slice(&validate(dir.path(), true).stdout).unwrap();
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(!message.contains("candidate"), "{message}");
}

/// XIAO w2 (RT-ARCH-771): a design.json parse error leads with the file name,
/// in text and in JSON.
#[test]
fn design_manifest_parse_error_leads_with_the_file_name() {
    let dir = direct_copy(json!({}));
    let manifest_path = dir.path().join("design.json");
    let text = fs::read_to_string(&manifest_path).unwrap();
    let broken = format!("{},\n}}\n", text.trim_end().trim_end_matches('}'));
    fs::write(&manifest_path, broken).unwrap();
    let root = text_root_cause(&validate(dir.path(), false));
    assert!(
        root.starts_with(&format!(
            "{}: ",
            manifest_path.canonicalize().unwrap().display()
        )),
        "{root}"
    );
    assert!(root.contains("trailing comma"), "{root}");
    let value: serde_json::Value =
        serde_json::from_slice(&validate(dir.path(), true).stdout).unwrap();
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(message.starts_with(&root), "{message}");
}

/// XIAO w2 (RT-ARCH-771): an unreadable declared source is an environment
/// error that names the file, in text and in JSON.
#[cfg(unix)]
#[test]
fn unreadable_source_is_an_environment_error_naming_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = direct_copy(json!({}));
    let source = dir.path().join("design.v");
    fs::set_permissions(&source, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&source).is_ok() {
        // A user that bypasses file permissions (root) cannot observe this.
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        eprintln!("skipped: file permissions are not enforced for this user");
        return;
    }
    let text = validate(dir.path(), false);
    let json = validate(dir.path(), true);
    fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
    let canonical = source.canonicalize().unwrap();
    let root = text_root_cause(&text);
    assert!(
        root.starts_with(&format!("{}: ", canonical.display())),
        "{root}"
    );
    assert!(root.contains("Permission denied"), "{root}");
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(value["class"], "environment_error", "{value}");
    assert_eq!(
        value["diagnostics"][0]["code"], "environment_error",
        "{value}"
    );
    let message = value["diagnostics"][0]["message"].as_str().unwrap();
    assert!(message.starts_with(&root), "{message}");
}

/// XIAO w3: the environment error for an unreadable declared source names
/// that file as its source reference, with no digest because no bytes were
/// read.
#[cfg(unix)]
#[test]
fn unreadable_source_is_the_environment_error_source_ref() {
    use std::os::unix::fs::PermissionsExt;
    let dir = direct_copy(json!({}));
    let devices = dir.path().join("devices.v");
    fs::write(&devices, "module devices_unused;\nendmodule\n").unwrap();
    let manifest_path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["sources"] = json!(["devices.v", "design.v"]);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::set_permissions(&devices, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&devices).is_ok() {
        fs::set_permissions(&devices, fs::Permissions::from_mode(0o644)).unwrap();
        eprintln!("skipped: file permissions are not enforced for this user");
        return;
    }
    let json = validate(dir.path(), true);
    fs::set_permissions(&devices, fs::Permissions::from_mode(0o644)).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(value["class"], "environment_error", "{value}");
    let diagnostic = &value["diagnostics"][0];
    assert_eq!(
        diagnostic["source_refs"],
        json!([{"document": {"path": "devices.v"}}]),
        "{value}"
    );
}
