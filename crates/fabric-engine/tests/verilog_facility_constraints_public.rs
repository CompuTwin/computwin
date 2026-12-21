#![cfg(feature = "verilog")]
//! Public facility-constraints project (RT-ARCH-809): verified by analysis, and equal to the owned
//! negative fixture minus its power cap, which admission rejects.
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

use crate::facility_source_oracle::{
    assert_authored_context, assert_mechanics, assert_mutations_rejected, authored_context, check,
    compile_path, BuiltFacility,
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Copy the owned negative fixture's inputs, optionally with its power cap.
fn fixture(power: bool) -> tempfile::TempDir {
    let fixture = root().join("tests/fixtures/verilog/facility-constraints");
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for file in ["design.v", "constraints.tcl", "power.tcl", "spec.json"] {
        fs::copy(fixture.join(file), tmp.path().join(file)).unwrap();
    }
    for library in [
        "devices/facility_evolution.v",
        "topologies/edge_enterprise.v",
    ] {
        fs::copy(
            root().join("libraries").join(library),
            tmp.path()
                .join("lib")
                .join(library.rsplit('/').next().unwrap()),
        )
        .unwrap();
    }
    let mut constraints = vec!["constraints.tcl"];
    if power {
        constraints.push("power.tcl");
    }
    let manifest = json!({"format": "computwin.design.v1", "top": "design",
        "sources": ["design.v"], "library_dirs": ["lib"],
        "specifications": ["spec.json"], "constraints": constraints});
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}

fn public() -> BuiltFacility {
    let design = root().join("examples/designs/facility-constraints/design.v");
    assert!(
        design.is_file(),
        "missing public project: {}",
        design.display()
    );
    compile_path(&design).unwrap_or_else(|e| panic!("public facility-constraints: {e:#}"))
}

#[test]
fn public_project_satisfies_the_hall_and_mechanics_formulas() {
    let context = authored_context("facility-constraints");
    assert_eq!(
        context["facility"]["obstacles"].as_array().unwrap().len(),
        2
    );
    let native = public();
    check(&native);
    assert_authored_context(&native.fabric, &context);
    let mv =
        fabric_engine::materialization::materialize(&native.fabric, Default::default()).unwrap();
    assert_mechanics(&mv, &context);
    assert!(
        native.fabric.power_domains.is_empty(),
        "the original's unassessed PDU cap is not invented as a native budget"
    );
}

/// The checks reject deliberately wrong halls and wrong mechanics.
#[test]
fn analysis_rejects_a_wrong_hall_and_wrong_mechanics() {
    let native = public();
    assert_mutations_rejected(&native.fabric);
    let context = authored_context("facility-constraints");
    let mv =
        fabric_engine::materialization::materialize(&native.fabric, Default::default()).unwrap();
    let mut heavier = context.clone();
    heavier["cable_classes"]["mpo8_400g_fiber"]["weight_kg_per_m"] = json!(0.5);
    assert!(std::panic::catch_unwind(|| assert_mechanics(&mv, &heavier)).is_err());
    let mut tighter = context.clone();
    for p in tighter["pathways"].as_array_mut().unwrap() {
        for s in p["segments"].as_array_mut().unwrap() {
            if s.get("max_bundle_kg_per_m").is_some() {
                s["max_bundle_kg_per_m"] = json!(0.5);
            }
        }
    }
    assert!(std::panic::catch_unwind(|| assert_mechanics(&mv, &tighter)).is_err());
    let mut moved = context;
    moved["facility"]["obstacles"][0]["id"] = json!("other");
    assert!(!crate::facility_source_oracle::contains(
        &moved["facility"],
        &serde_json::to_value(&native.fabric).unwrap()["facility"]
    ));
}

#[test]
fn public_project_equals_the_fixture_corrective_control() {
    let control = fixture(false);
    let expected = compile_path(&control.path().join("design.v"))
        .unwrap_or_else(|e| panic!("fixture control: {e:#}"));
    let actual = public();
    let (a, e) = (
        serde_json::to_value(&actual.fabric).unwrap(),
        serde_json::to_value(&expected.fabric).unwrap(),
    );
    let mut diffs = Vec::new();
    json_diff("", &a, &e, &mut diffs);
    // Library paths are provenance of where the sources were read, not model facts.
    diffs.retain(|d| !d.starts_with("/source_origins"));
    assert!(
        diffs.is_empty(),
        "public vs fixture control: {:?}",
        &diffs[..diffs.len().min(10)]
    );
    // The project files are byte-identical to the fixture's control inputs.
    for (public_file, fixture_file) in [
        (
            "examples/designs/facility-constraints/design.v",
            "tests/fixtures/verilog/facility-constraints/design.v",
        ),
        (
            "examples/designs/facility-constraints/constraints.tcl",
            "tests/fixtures/verilog/facility-constraints/constraints.tcl",
        ),
        (
            "specifications/configured/facility-constraints.json",
            "tests/fixtures/verilog/facility-constraints/spec.json",
        ),
    ] {
        assert_eq!(
            fs::read(root().join(public_file)).unwrap(),
            fs::read(root().join(fixture_file)).unwrap(),
            "{public_file}"
        );
    }
}

#[test]
fn adding_the_power_budget_is_rejected_because_member_power_is_unknown() {
    let negative = fixture(true);
    let error = compile_path(&negative.path().join("design.v"))
        .err()
        .expect("an unverifiable hard power cap must be rejected");
    let message = format!("{error:#}");
    assert!(
        message.contains("power budget DC/HALL")
            && message.contains("power_basis fact at DC/HALL/ROW_0"),
        "{message}"
    );
}

fn json_diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x
                .keys()
                .chain(y.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                json_diff(
                    &format!("{path}/{k}"),
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                json_diff(&format!("{path}/{i}"), p, q, out);
            }
        }
        _ if a != b => out.push(format!("{path}: {a} != {b}")),
        _ => {}
    }
}
