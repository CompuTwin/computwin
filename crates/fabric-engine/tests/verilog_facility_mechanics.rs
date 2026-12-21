#![cfg(feature = "verilog")]
//! Authored cable mechanics and pathway load limits of the weighted-trunk and segment-limited
//! facility steps (RT-ARCH-809): cable mass and trunk-group splitting are formulas of the authored
//! class weight, trunk override and bundle limit, not a saved expansion.
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

use crate::facility_source_oracle::{
    self, assert_authored_context, assert_mechanics, authored_context, check, compile_path,
    BuiltFacility,
};
use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The authored mechanics survive into the model and drive its trunk groups; a persisted model
/// cannot be forged by editing the trunk override.
fn assert_mechanics_of(native: &BuiltFacility, context: &Value) {
    check(native);
    assert_authored_context(&native.fabric, context);
    let mv =
        fabric_engine::materialization::materialize(&native.fabric, Default::default()).unwrap();
    assert_mechanics(&mv, context);
    assert!(native.fabric.cable_overrides.is_empty());
    assert!(native.fabric.cable_route_assignments.is_empty());
    assert_eq!(native.fabric.trunk_overrides.len(), 1);
    let forged_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(forged_dir.path().join("trust")).unwrap();
    fs::copy(
        native.archive_dir.path().join(MODEL_FILE),
        forged_dir.path().join(MODEL_FILE),
    )
    .unwrap();
    fs::copy(
        native.archive_dir.path().join(SEAL_FILE),
        forged_dir.path().join(SEAL_FILE),
    )
    .unwrap();
    let sqlite_path = forged_dir.path().join(MODEL_FILE);
    {
        let db = rusqlite::Connection::open(&sqlite_path).unwrap();
        let mut tampered = false;
        let mut stmt = db
            .prepare("select id,value from component_specification")
            .unwrap();
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for (id, text) in rows {
            let mut spec: Value = serde_json::from_str(&text).unwrap();
            for_each_object(&mut spec, &mut |object| {
                if let Some(Value::Array(trunks)) = object.get_mut("trunk_overrides") {
                    if let Some(trunk) = trunks.first_mut() {
                        trunk["weight_kg_per_m"] = json!(3.3);
                        tampered = true;
                    }
                }
            });
            if tampered {
                db.execute(
                    "update component_specification set value=? where id=?",
                    rusqlite::params![spec.to_string(), id],
                )
                .unwrap();
                break;
            }
        }
        assert!(tampered, "persisted model carries the trunk override");
    }
    assert!(
        physical::open_archive(forged_dir.path()).is_err(),
        "unresealed trunk-override forgery must fail integrity check"
    );
    let resealed = physical::seal(&sqlite_path).unwrap();
    fs::write(
        forged_dir.path().join(SEAL_FILE),
        resealed.to_json().unwrap(),
    )
    .unwrap();
    let (_, db) = physical::open_archive(forged_dir.path()).unwrap();
    let error = physical::load_primary(&db).unwrap_err();
    assert!(
        format!("{error:#}").contains("binding"),
        "resealed specification tamper must fail binding check: {error:#}"
    );
}

fn for_each_object(value: &mut Value, visit: &mut dyn FnMut(&mut serde_json::Map<String, Value>)) {
    match value {
        Value::Object(object) => {
            visit(object);
            for child in object.values_mut() {
                for_each_object(child, visit);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| for_each_object(v, visit)),
        _ => {}
    }
}

/// Compile a copied project after rewriting its datacenter physical context.
fn mutated(name: &str, edit: impl FnOnce(&mut Value)) -> anyhow::Result<fabric_model::FabricDef> {
    let copied = facility_source_oracle::copied(name);
    let path = copied.path().join("spec.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let datacenter = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["kind"] == "datacenter")
        .unwrap();
    edit(&mut datacenter["physical_context"]);
    fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let fabric = compile_path(&copied.path().join("design.v"))?.fabric;
    fabric_engine::materialization::materialize(&fabric, Default::default())?;
    Ok(fabric)
}

fn assert_mechanics_controls(name: &str) {
    let missing = mutated(name, |c| {
        c.as_object_mut().unwrap().remove("cable_classes");
    })
    .unwrap_err();
    assert!(
        format!("{missing:#}").contains("authoritative weight_kg_per_m"),
        "{missing:#}"
    );
    let not_rack = mutated(name, |c| {
        c["trunk_overrides"][0]["racks"][1] = json!("HALL/SPINE_ROW/rack/spine");
    })
    .unwrap_err();
    assert!(
        format!("{not_rack:#}").contains("not a rack instance"),
        "{not_rack:#}"
    );
    let ambiguous = mutated(name, |c| {
        let class = c["cable_classes"]["mpo8_400g_fiber"].clone();
        c["cable_classes"]["duplicate"] = class;
    })
    .unwrap_err();
    assert!(
        format!("{ambiguous:#}").contains("ambiguously match"),
        "{ambiguous:#}"
    );
    let unsourced = mutated(name, |c| {
        c["trunk_overrides"][0]["source"] = json!("");
    })
    .unwrap_err();
    assert!(
        format!("{unsourced:#}").contains("requires a source"),
        "{unsourced:#}"
    );
    // The override is effective: changing it moves exactly that trunk's mass.
    let heavier = mutated(name, |c| {
        c["trunk_overrides"][0]["weight_kg_per_m"] = json!(4.0);
    })
    .unwrap();
    let base = native(name);
    let a = facility_source_oracle::group_weights(
        &fabric_engine::materialization::materialize(&base.fabric, Default::default()).unwrap(),
    );
    let b = facility_source_oracle::group_weights(
        &fabric_engine::materialization::materialize(&heavier, Default::default()).unwrap(),
    );
    let changed: Vec<_> = a.keys().filter(|k| a[*k] != b[*k]).collect();
    assert_eq!(
        changed,
        [&[
            "DC/HALL/LEAF_ROW/racks[2]/rack".to_owned(),
            "DC/HALL/SPINE_ROW/rack".to_owned()
        ]]
    );
    assert_eq!(a.len(), b.len());
}

fn native(name: &str) -> BuiltFacility {
    let project = root().join(format!(
        "examples/designs/facility-evolution-{name}/design.v"
    ));
    assert!(
        project.is_file(),
        "missing full original native facility counterpart: {}",
        project.display()
    );
    let copied = facility_source_oracle::copied(name);
    let native = compile_path(&copied.path().join("design.v"))
        .unwrap_or_else(|e| panic!("native facility {name}: {e:#}"));
    drop(copied);
    native
}

#[test]
fn weighted_trunks_apply_the_authored_bundle_weight() {
    let native = native("04_weighted_trunks");
    let context = authored_context("facility-evolution-04_weighted_trunks");
    assert_mechanics_of(&native, &context);
    assert_mechanics_controls("04_weighted_trunks");
}

#[test]
fn segment_limited_trunks_split_into_bundles_under_the_limit() {
    let native = native("05_segment_limited_split");
    let context = authored_context("facility-evolution-05_segment_limited_split");
    assert_mechanics_of(&native, &context);
    // The 8-cable uplink bundles (3.04 kg/m) exceed the 1.0 kg/m limit and split in four.
    let mv =
        fabric_engine::materialization::materialize(&native.fabric, Default::default()).unwrap();
    let splits = mv.trunk_groups.iter().filter(|g| g.split_count > 1).count();
    assert_eq!(splits, 4 * 4, "four leaf bundles in four parts each");
    assert_mechanics_controls("05_segment_limited_split");
}

/// Copy the owned facility-constraints fixture, optionally with its power cap.
fn constraints_fixture(power: bool) -> tempfile::TempDir {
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

/// The original's 80 kW PDU caps rows whose power is unknown. Native admission
/// rejects that unverifiable hard cap; the original only described it. The
/// separately labeled control without the cap matches every other authored fact.
#[test]
fn facility_constraints_original_rejects_its_unverifiable_power_cap() {
    let context = authored_context("facility-constraints");
    assert_eq!(
        context["facility"]["obstacles"].as_array().unwrap().len(),
        2
    );
    let power =
        fs::read_to_string(root().join("tests/fixtures/verilog/facility-constraints/power.tcl"))
            .unwrap();
    assert!(
        power.contains("RT_MAX_POWER_MILLIWATTS 80000000"),
        "the 80 kW cap is authored in power.tcl"
    );
    let negative = constraints_fixture(true);
    let error = compile_path(&negative.path().join("design.v"))
        .err()
        .expect("an unverifiable hard power cap must be rejected");
    let message = format!("{error:#}");
    assert!(
        message.contains("power budget DC/HALL")
            && message.contains("power_basis fact at DC/HALL/ROW_0"),
        "{message}"
    );
    let control = constraints_fixture(false);
    let native = compile_path(&control.path().join("design.v"))
        .unwrap_or_else(|e| panic!("facility constraints control: {e:#}"));
    drop(control);
    assert_mechanics_of(&native, &context);
    assert!(native.fabric.power_domains.is_empty());
}
