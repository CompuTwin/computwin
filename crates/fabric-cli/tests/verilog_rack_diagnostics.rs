use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("design.v");
    let source = fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "(* rt_spec=\"fixture.rack.v1\" *) module rack_model;",
    );
    fs::write(
        path,
        format!("{source}\nmodule design; rack_model rack(); endmodule\n"),
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"].as_array_mut().unwrap().push(json!({"id":"fixture.rack.v1","revision":"1","kind":"rack","source":{"title":"Test rack","reference":"fixture","revision":"1"},"facts":{"rack_units":{"value":{"literal":4},"unit":"rack_units"}}}));
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["placements.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    dir
}
fn validate(dir: &std::path::Path, source: &str) -> (bool, Value) {
    fs::write(dir.join("placements.tcl"), source).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(dir.join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&result.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&result.stderr)));
    if !result.status.success() {
        assert_eq!(value["authority"]["evidence_level"], "diagnostic_only");
        assert!(value.get("model").is_none() && value.get("snapshot").is_none());
    }
    (result.status.success(), value)
}
#[test]
fn actual_rack_overlap_has_both_typed_clauses_and_selected_specification_context() {
    let dir = project();
    let (ok, value) = validate(dir.path(), "set_property RT_RACK_U 1 [get_cells rack/left]\nset_property RT_RACK_U 3 [get_cells rack/right]\n");
    assert!(ok, "valid neighbor control: {value}");
    let output = dir.path().join("valid.graph");
    let built = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(dir.path().join("design.v"))
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert!(output.is_dir());
    let (ok, value) = validate(dir.path(), "set_property RT_RACK_U 1 [get_cells rack/left]\nset_property RT_RACK_U 2 [get_cells rack/right]\n");
    assert!(!ok);
    assert_eq!(value["class"], "infeasible");
    let diagnostic = &value["diagnostics"][0];
    let clauses = diagnostic["obligations"].as_array().unwrap();
    assert_eq!(
        clauses.len(),
        2,
        "overlap must retain both actual placement clauses: {value}"
    );
    assert_eq!(clauses[0]["target"], "rack/left");
    assert_eq!(clauses[1]["target"], "rack/right");
    for (index, clause) in clauses.iter().enumerate() {
        assert_eq!(clause["property"], "RT_RACK_U");
        assert_eq!(clause["source_refs"][0]["line"], index + 1);
    }
    let context = &diagnostic["rack_placement"];
    assert_eq!(context["rack"]["path"], "rack");
    assert_eq!(context["rack"]["specification_id"], "fixture.rack.v1");
    assert_eq!(context["rack"]["capacity_u"], 4);
    assert_eq!(context["devices"].as_array().unwrap().len(), 2);
    for device in context["devices"].as_array().unwrap() {
        assert_eq!(device["specification_id"], "example.server.v1");
        assert_eq!(device["height_u"], 2);
    }
    assert_eq!(value["authority"]["evidence_level"], "diagnostic_only");
    assert!(value.get("model").is_none() && value.get("snapshot").is_none());
}

#[test]
fn capacity_and_missing_dimensions_have_distinct_classes_without_fabricated_facts() {
    for missing in [None, Some(0usize), Some(2usize)] {
        let dir = project();
        if let Some(index) = missing {
            let path = dir.path().join("devices.json");
            let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            specs["components"][index]["facts"]["rack_units"]["value"] =
                json!({"unknown":"not specified"});
            if index == 0 {
                specs["components"][0]["id"] = json!("example.server.alternative.v2");
                specs["components"][0]["revision"] = json!("2");
                let hdl = dir.path().join("design.v");
                fs::write(
                    &hdl,
                    fs::read_to_string(&hdl)
                        .unwrap()
                        .replace("example.server.v1", "example.server.alternative.v2"),
                )
                .unwrap();
            }
            fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
        }
        let (ok, value) = validate(
            dir.path(),
            "set_property RT_RACK_U 4 [get_cells rack/left]\n",
        );
        assert!(!ok);
        assert_eq!(
            value["class"],
            if missing.is_some() {
                "incomplete_facts"
            } else {
                "infeasible"
            },
            "{value}"
        );
        assert_eq!(
            value["outcome"],
            if missing.is_some() {
                "failed"
            } else {
                "rejected"
            }
        );
        let diagnostic = &value["diagnostics"][0];
        assert_eq!(diagnostic["obligations"][0]["target"], "rack/left");
        assert_eq!(diagnostic["obligations"][0]["source_refs"][0]["line"], 1);
        let context = &diagnostic["rack_placement"];
        assert_eq!(context["rack"]["specification_id"], "fixture.rack.v1");
        assert_eq!(
            context["devices"][0]["specification_id"],
            if missing == Some(0) {
                "example.server.alternative.v2"
            } else {
                "example.server.v1"
            }
        );
        assert_eq!(context["devices"][0]["start_u"], 4);
        if missing == Some(0) {
            assert!(context["devices"][0].get("height_u").is_none());
        } else {
            assert_eq!(context["devices"][0]["height_u"], 2);
        }
        if missing == Some(2) {
            assert!(context["rack"].get("capacity_u").is_none());
        } else {
            assert_eq!(context["rack"]["capacity_u"], 4);
        }
    }
}

#[test]
fn absent_physical_rack_owner_retains_clause_without_inventing_owner() {
    let dir = project();
    let path = dir.path().join("design.v");
    let source = fs::read_to_string(&path)
        .unwrap()
        .replace("(* rt_spec=\"fixture.rack.v1\" *) ", "");
    fs::write(path, source).unwrap();
    let (ok, value) = validate(
        dir.path(),
        "set_property RT_RACK_U 1 [get_cells rack/left]\n",
    );
    assert!(!ok);
    assert_eq!(value["class"], "invalid_constraint", "{value}");
    let diagnostic = &value["diagnostics"][0];
    assert_eq!(diagnostic["obligations"][0]["target"], "rack/left");
    assert!(diagnostic["rack_placement"].get("rack").is_none());
    assert_eq!(
        diagnostic["rack_placement"]["devices"][0]["path"],
        "rack/left"
    );
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The shipped rack-to-chip project, relocated with its libraries.
fn rack_to_chip(constraints: Option<&str>) -> tempfile::TempDir {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root.join("examples/designs/rack-to-chip"), dir.path());
    copy_tree(&root.join("libraries"), &dir.path().join("libraries"));
    copy_tree(
        &root.join("specifications"),
        &dir.path().join("specifications"),
    );
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["libraries/devices", "libraries/topologies"]);
    manifest["specifications"] = json!(["specifications/illustrative.json"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    if let Some(extra) = constraints {
        let path = dir.path().join("constraints.tcl");
        let base = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{base}{extra}")).unwrap();
    }
    dir
}

fn validate_rack(dir: &std::path::Path) -> (bool, Value) {
    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(dir.join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&result.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&result.stderr)));
    if !result.status.success() {
        assert_eq!(value["authority"]["evidence_level"], "diagnostic_only");
        assert!(value.get("model").is_none() && value.get("snapshot").is_none());
    }
    (result.status.success(), value)
}

#[test]
fn rack_to_chip_constraint_failures_cite_exact_source_lines_and_targets() {
    // Baseline: the satisfied hard placement and instance-specific port binding.
    let dir = rack_to_chip(None);
    let (ok, value) = validate_rack(dir.path());
    assert!(ok, "baseline rack-to-chip must validate: {value}");
    let baseline_lines = fs::read_to_string(dir.path().join("constraints.tcl"))
        .unwrap()
        .lines()
        .count();
    // A conflicting hard slot on one computer: both actual clauses are cited.
    let dir = rack_to_chip(Some(
        "set_property RT_RACK_U 2 [get_cells {rack/servers[0]/host}]\n",
    ));
    let (ok, value) = validate_rack(dir.path());
    assert!(!ok);
    let text = value.to_string();
    assert!(
        text.contains("rack/servers[0]/host"),
        "conflict names its exact target: {value}"
    );
    let lines: Vec<u64> = value["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|d| d["obligations"].as_array().cloned().unwrap_or_default())
        .flat_map(|o| o["source_refs"].as_array().cloned().unwrap_or_default())
        .filter_map(|r| r["line"].as_u64())
        .collect();
    assert!(
        lines.contains(&(baseline_lines as u64 + 1)),
        "added conflicting clause line {} missing: {value}",
        baseline_lines + 1
    );
    // A removed target is rejected with its exact clause line, never dropped.
    let dir = rack_to_chip(Some(
        "set_property RT_RACK_U 21 [get_cells {rack/servers[8]/host}]\n",
    ));
    let (ok, value) = validate_rack(dir.path());
    assert!(!ok);
    let diagnostic = &value["diagnostics"][0];
    assert_eq!(diagnostic["code"], "missing_required_target", "{value}");
    assert_eq!(diagnostic["operation"]["property"], "RT_RACK_U");
    assert_eq!(
        diagnostic["source_refs"][0]["line"],
        baseline_lines as u64 + 1,
        "{value}"
    );
}

/// RT-ARCH-128 box 3(c): a native error raised after lowering (rack overlap)
/// maps each overlapping device and its rack back to the authored HDL
/// instance declaration, with the captured document digest.
#[test]
fn native_overlap_error_names_authored_instance_and_source_line() {
    use sha2::{Digest, Sha256};
    let dir = project();
    // Span one instance over two lines so the citation must be the line that
    // opens the declaration, not the line where it ends.
    let path = dir.path().join("design.v");
    let single = "server right(.uplink(right_end));";
    let source = fs::read_to_string(&path).unwrap();
    assert_eq!(source.matches(single).count(), 1, "{source}");
    let source = source.replace(single, "server right(\n        .uplink(right_end));");
    fs::write(&path, &source).unwrap();
    let line_of = |needle: &str| {
        let matches: Vec<_> = source
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(needle))
            .map(|(index, _)| index as u64 + 1)
            .collect();
        assert_eq!(matches.len(), 1, "{needle} must be declared once");
        matches[0]
    };
    let digest = format!("{:x}", Sha256::digest(source.as_bytes()));
    // Control: the same project without the overlap builds.
    let (ok, value) = validate(dir.path(), "set_property RT_RACK_U 1 [get_cells rack/left]\nset_property RT_RACK_U 3 [get_cells rack/right]\n");
    assert!(ok, "valid neighbor control: {value}");
    let (ok, value) = validate(dir.path(), "set_property RT_RACK_U 1 [get_cells rack/left]\nset_property RT_RACK_U 2 [get_cells rack/right]\n");
    assert!(!ok);
    let context = &value["diagnostics"][0]["rack_placement"];
    let check = |reference: &Value, needle: &str| {
        let declaration = &reference["declaration"];
        assert_eq!(
            declaration["line"],
            line_of(needle),
            "{} must cite the line declaring `{needle}`: {value}",
            reference["path"]
        );
        // Project-relative, never the host path of the temporary project.
        assert_eq!(declaration["document"]["path"], "design.v", "{value}");
        assert_eq!(declaration["document"]["sha256"], digest, "{value}");
    };
    check(&context["rack"], "rack_model rack(");
    let devices = context["devices"].as_array().unwrap();
    assert_eq!(devices[0]["path"], "rack/left");
    check(&devices[0], "server left(");
    assert_eq!(devices[1]["path"], "rack/right");
    check(&devices[1], "server right(");
}

/// RT-ARCH-772 (XIAO dogfooding): a design that places some devices warns
/// about the unplaced ones: here rack/tor_b_switch inside the rack, and the
/// two spines that have no rack at all. A warning does not fail validation.
#[test]
fn unplaced_device_inside_a_rack_is_reported() {
    let dir = rack_to_chip(None);
    let path = dir.path().join("constraints.tcl");
    let line = "    set_property RT_RACK_U 40 [get_cells {tor_b_switch}]\n";
    let source = fs::read_to_string(&path).unwrap();
    assert!(source.contains(line));
    fs::write(&path, source.replace(line, "")).unwrap();

    let (ok, value) = validate_rack(dir.path());
    assert!(ok, "a placement coverage warning does not fail: {value}");
    let text = value.to_string();
    assert!(text.contains("verify.RackPlacementCoverage"), "{value}");
    for fragment in [
        "3 of 12 devices have no rack placement",
        "rack/tor_b_switch (inside rack rack)",
        "spine_a (no rack ancestor)",
        "spine_b (no rack ancestor)",
    ] {
        assert!(text.contains(fragment), "missing {fragment:?}: {value}");
    }

    let result = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(dir.path().join("design.v"))
        .args(["--checks", "verify.RackPlacementCoverage"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
