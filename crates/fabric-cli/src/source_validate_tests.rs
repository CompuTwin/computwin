//! Shared fixture builders and child runner used by CLI validation and workspace unit tests.
use crate::cli::ValidateFormat;
use crate::cmd::{cmd_validate, AuthorityPolicy};
use crate::term_graph_tests::design;
use crate::term_validate_tests::comparable;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const BEGIN: &str = "<<<r901-output>>>";
const END_OK: &str = "<<<r901-ok>>>";
const END_ERR: &str = "<<<r901-error>>>";

type Ran = std::result::Result<String, String>;

/// The child: runs when `R901_CHILD` names a command, does nothing otherwise.
#[test]
fn law_child() {
    let Ok(spec) = std::env::var("R901_CHILD") else {
        return;
    };
    let spec: Value = serde_json::from_str(&spec).unwrap();
    let input = PathBuf::from(spec["input"].as_str().unwrap());
    let denied: Vec<String> = spec["deny"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default();
    let format = match spec["format"].as_str() {
        Some("json") => ValidateFormat::Json,
        Some("validation-report-v1") => ValidateFormat::ValidationReportV1,
        _ => ValidateFormat::Text,
    };
    let checks = spec["checks"].as_str().map(str::to_owned);
    let temp_root = spec["temp_root"].as_str().map(PathBuf::from);
    println!("{BEGIN}");
    let result = cmd_validate(
        &input,
        checks,
        &denied,
        format,
        temp_root.as_deref(),
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
        None,
    );
    match result {
        Ok(()) => println!("{END_OK}"),
        Err(error) => println!("{END_ERR} {error:#}"),
    }
}

fn run(spec: &Value) -> Ran {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "source_validate_tests::law_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("R901_CHILD", spec.to_string())
        .env_remove("RUST_LOG")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let (_, from) = text.split_once(&format!("{BEGIN}\n")).unwrap_or_else(|| {
        panic!(
            "no output of the child:\n{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    if let Some((printed, _)) = from.split_once(END_OK) {
        Ok(comparable(printed))
    } else if let Some((printed, error)) = from.split_once(END_ERR) {
        Err(format!(
            "{}\nERROR {}",
            comparable(printed),
            error.lines().next().unwrap_or_default().trim()
        ))
    } else {
        panic!("the child did not finish:\n{text}")
    }
}

const FORMATS: [&str; 3] = ["text", "json", "validation-report-v1"];

fn modes() -> Vec<(
    String,
    Option<&'static str>,
    Vec<&'static str>,
    &'static str,
)> {
    let mut modes = Vec::new();
    for format in FORMATS {
        modes.push((format!("{format} default"), None, vec![], format));
        modes.push((
            format!("{format} --checks graph."),
            Some("graph."),
            vec![],
            format,
        ));
        modes.push((
            format!("{format} --checks verify.,graph.no_bridges"),
            Some("verify.,graph.no_bridges"),
            vec![],
            format,
        ));
        modes.push((
            format!("{format} --deny-warning"),
            None,
            vec!["verify.CableLengthFeasibility"],
            format,
        ));
    }
    modes
}

/// How many modes [`hold_equal`] compares.
pub(crate) fn modes_len() -> usize {
    modes().len()
}

/// The document `validate <input> --format json` prints on the term track.
pub(crate) fn validate_json(input: &Path) -> Value {
    let ran = run(&json!({"input": input, "format": "json", "checks": null, "deny": []}));
    let printed = match ran {
        Ok(printed) => printed,
        Err(failed) => failed.split("\nERROR ").next().unwrap().to_owned(),
    };
    serde_json::Deserializer::from_str(&printed.replace("<ms>", "0"))
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap_or_else(|error| panic!("{error}: {printed}"))
}

fn parse_doc(ran: &Ran) -> Value {
    let printed = match ran {
        Ok(printed) => printed.as_str(),
        Err(failed) => failed.split("\nERROR ").next().unwrap(),
    };
    serde_json::Deserializer::from_str(&printed.replace("<ms>", "0"))
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap_or_else(|error| panic!("{error}: {printed}"))
}

/// Every validation mode produces identical results across `design.v` and `design.json`,
/// conserves summary counts across formats, and when buildable agrees with source-free
/// validation of the saved archive.
pub(crate) fn hold_equal(name: &str, input: &Path) -> (usize, usize) {
    let alternate = if input.file_name().is_some_and(|f| f == "design.v") {
        let manifest = input.with_file_name("design.json");
        manifest.is_file().then_some(manifest)
    } else {
        let verilog = input.with_file_name("design.v");
        verilog.is_file().then_some(verilog)
    };
    let saved_root = tempfile::tempdir().unwrap();
    let saved_dir = saved_root.path().join("saved.graph");
    let saved = crate::cmd::cmd_build(
        input,
        &saved_dir,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .ok()
    .map(|()| saved_dir);

    let (mut compared, mut errors) = (0, 0);
    for (context, checks, deny, format) in modes() {
        let spec = |target: &Path| json!({"input": target, "format": format, "checks": checks, "deny": deny});
        let primary = run(&spec(input));
        if let Some(alt) = &alternate {
            let alt_run = run(&spec(alt));
            assert_eq!(
                primary, alt_run,
                "{name} ({context}): design.v and design.json outputs differ"
            );
        }
        if format == "json" {
            let doc = parse_doc(&primary);
            if let Some(rows) = doc["checks"].as_array() {
                if let Some(filter) = checks {
                    let needles: Vec<&str> = filter.split(',').collect();
                    for row in rows {
                        let check_name = row["check_name"].as_str().unwrap();
                        assert!(
                            needles.iter().any(|needle| check_name.contains(needle)),
                            "{name} ({context}): row {check_name} escaped filter {filter}"
                        );
                    }
                }
                let failed_errors = rows
                    .iter()
                    .filter(|r| r["passed"] == false && r["severity"] == "error")
                    .count() as u64;
                let summary_errors = doc["summary"]["failed_errors"].as_u64().unwrap();
                if checks.is_none() {
                    assert_eq!(
                        summary_errors, failed_errors,
                        "{name} ({context}): summary error count disagrees with unfiltered rows"
                    );
                } else {
                    assert!(
                        summary_errors >= failed_errors,
                        "{name} ({context}): filtered rows exceed full summary errors"
                    );
                }
                let denied_warnings = rows
                    .iter()
                    .filter(|r| {
                        r["passed"] == false
                            && r["severity"] == "warning"
                            && deny.iter().any(|d| r["check_name"].as_str().unwrap() == *d)
                    })
                    .count() as u64;
                assert_eq!(
                    primary.is_err(),
                    summary_errors > 0 || denied_warnings > 0,
                    "{name} ({context}): exit status disagrees with full summary and denied warnings"
                );
                if let Some(saved_graph) = &saved {
                    let saved_doc = parse_doc(&run(&spec(saved_graph)));
                    let saved_rows: Vec<&Value> = saved_doc["checks"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|r| r["check_name"] != "validate.rederivation")
                        .collect();
                    let source_rows: Vec<&Value> = rows.iter().collect();
                    assert_eq!(
                        source_rows, saved_rows,
                        "{name} ({context}): source and saved archive check rows differ"
                    );
                }
            }
        }
        compared += 1;
        errors += usize::from(primary.is_err());
    }
    (compared, errors)
}

/// A copy of the design `name` in a temporary directory, with `edit` applied to its constraints.
pub(crate) fn variant(
    name: &str,
    edit: impl FnOnce(String) -> String,
) -> (tempfile::TempDir, PathBuf) {
    let source = design(name);
    let source = source.parent().unwrap();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    for file in std::fs::read_dir(source).unwrap() {
        let file = file.unwrap();
        if file.path().is_file() {
            std::fs::copy(file.path(), dir.join(file.file_name())).unwrap();
        }
    }
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    let mut copied = Vec::new();
    for (index, item) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications-{index}.json");
        std::fs::copy(source.join(item.as_str().unwrap()), dir.join(&name)).unwrap();
        copied.push(json!(name));
    }
    manifest["specifications"] = json!(copied);
    std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
    let constraints = std::fs::read_to_string(source.join("constraints.tcl")).unwrap();
    std::fs::write(dir.join("constraints.tcl"), edit(constraints)).unwrap();
    let path = dir.join("design.v");
    (root, path)
}

/// Each of two directly authored rack scopes owns a choice.
pub(crate) fn two_rack_choices(hop_limit: u32) -> (tempfile::TempDir, PathBuf) {
    let (root, path) = variant("lane-shuffle-800g", |tcl| {
        let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
        assert!(tcl.contains(fixed) && tcl.contains("RT_MAX_HOP_COUNT 10"));
        tcl.replace(
            fixed,
            "set_property RT_ALLOWED_RACK_U {1 4} [get_cells eor]",
        )
        .replace(
            "RT_MAX_HOP_COUNT 10",
            &format!("RT_MAX_HOP_COUNT {hop_limit}"),
        )
    });
    let source = path.with_file_name("design.v");
    let design = std::fs::read_to_string(&source).unwrap();
    let plane = "ls8_plane plane();";
    assert!(design.contains(plane));
    std::fs::write(
        source,
        design.replace(plane, "ls8_plane plane(); ls8_plane extra();"),
    )
    .unwrap();
    (root, path)
}

/// Each repeated parent contributes one structural path to the choice scope.
pub(crate) fn rack_choices_in_repeated_parents(hop_limit: u32) -> (tempfile::TempDir, PathBuf) {
    let (root, path) = two_rack_choices(hop_limit);
    let source = path.with_file_name("design.v");
    let design = std::fs::read_to_string(&source).unwrap();
    let top = "module design;\n    ls8_plane plane(); ls8_plane extra();\nendmodule";
    assert!(design.contains(top));
    std::fs::write(
        &source,
        design.replace(
            top,
            "module ls8_scope;\n    ls8_plane plane();\nendmodule\n\n\
             module design;\n    ls8_scope plane(); ls8_scope extra();\nendmodule",
        ),
    )
    .unwrap();
    (root, path)
}

/// Both cells in each repeated parent contribute a distinct choice scope.
pub(crate) fn rack_choices_at_multiple_paths_in_repeated_parents(
    hop_limit: u32,
) -> (tempfile::TempDir, PathBuf) {
    let (root, path) = rack_choices_in_repeated_parents(hop_limit);
    let source = path.with_file_name("design.v");
    let design = std::fs::read_to_string(&source).unwrap();
    let scope = "module ls8_scope;\n    ls8_plane plane();\nendmodule";
    assert!(design.contains(scope));
    std::fs::write(
        source,
        design.replace(
            scope,
            "module ls8_scope;\n    ls8_plane plane(); ls8_plane other();\nendmodule",
        ),
    )
    .unwrap();
    (root, path)
}

/// The declaring plane has placing cells under two structural parent types.
pub(crate) fn rack_choices_across_repeated_parent_types(
    hop_limit: u32,
) -> (tempfile::TempDir, PathBuf) {
    let (root, path) = rack_choices_in_repeated_parents(hop_limit);
    let source = path.with_file_name("design.v");
    let design = std::fs::read_to_string(&source).unwrap();
    let top = "module design;
    ls8_scope plane(); ls8_scope extra();
endmodule";
    assert!(design.contains(top));
    std::fs::write(
        source,
        design.replace(
            top,
            "module ls8_paired;
    ls8_plane plane(); ls8_plane other();
endmodule

module design;
    ls8_scope plane(); ls8_scope extra(); ls8_paired paired();
endmodule",
        ),
    )
    .unwrap();
    (root, path)
}
