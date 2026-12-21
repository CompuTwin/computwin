//! Model-backed manufacturing roundtrip: CSV is a checked projection, never editable authority.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// RT-ARCH-1041: the bundle carries the sealed term model, never a flat snapshot.
const MODEL: &str = "manufacturing-model.sqlite";
const SEAL: &str = "manufacturing-model.seal.json";
const FLAT_MODEL: &str = "manufacturing-system-model.json";
const FLAT_SEAL: &str = "manufacturing-system-model.integrity.json";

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
fn copy_tree(source: &Path, target: &Path) {
    fs::create_dir_all(target).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target.join(entry.file_name()));
        } else {
            fs::copy(entry.path(), target.join(entry.file_name())).unwrap();
        }
    }
}
fn project(name: &str) -> tempfile::TempDir {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = tempfile::tempdir().unwrap();
    for directory in [
        format!("examples/designs/{name}"),
        "libraries".into(),
        "specifications/configured".into(),
        "scripts".into(),
    ] {
        copy_tree(&root.join(&directory), &out.path().join(directory));
    }
    out
}
fn export(workspace: &Path, output: &Path, explicit: bool) -> Output {
    let mut cmd = cli();
    cmd.env("COMPUTWIN_YOSYS", "/disabled/authoring-runtime")
        .arg("artifacts")
        .arg("--workspace")
        .arg(workspace)
        .arg("--output")
        .arg(output)
        .arg("--cable-schedule")
        .arg("--bom");
    if explicit {
        cmd.arg("--manufacturing");
    }
    cmd.output().unwrap()
}

#[test]
fn reused_binary_part_survives_model_backed_manufacturing_roundtrip_without_source() {
    let source = project("binary-cable-shuffle");
    let outputs = tempfile::tempdir().unwrap();
    let design = source
        .path()
        .join("examples/designs/binary-cable-shuffle/design.v");
    let workspace = outputs.path().join("original.workspace");
    ok(cli()
        .arg("design")
        .arg(&design)
        .arg("--workspace")
        .arg(&workspace)
        .output()
        .unwrap());
    let source_artifacts = outputs.path().join("source-artifacts");
    ok(cli()
        .arg("artifacts")
        .arg("--workspace")
        .arg(&workspace)
        .arg("--output")
        .arg(&source_artifacts)
        .output()
        .unwrap());

    let graph = outputs.path().join("binary.graph");
    ok(cli()
        .arg("build")
        .arg(&design)
        .arg("--output")
        .arg(&graph)
        .output()
        .unwrap());
    let database = graph.join(fabric_engine::model_store::MODEL_FILE);
    let model_bytes = fs::read(&database).unwrap();
    let seal_path = graph.join(fabric_engine::model_store::SEAL_FILE);
    let seal_bytes = fs::read(&seal_path).unwrap();
    drop(source);

    let retired = || {
        let mut command = cli();
        command.env("COMPUTWIN_YOSYS", "/disabled/authoring-runtime");
        command
    };
    let workspace = outputs.path().join("saved.workspace");
    ok(retired()
        .arg("design")
        .arg(&database)
        .arg("--workspace")
        .arg(&workspace)
        .output()
        .unwrap());
    let artifacts = outputs.path().join("artifacts");
    ok(export(&workspace, &artifacts, false));
    ok(retired()
        .arg("verify-artifacts")
        .arg(&artifacts)
        .arg("--workspace")
        .arg(&workspace)
        .output()
        .unwrap());
    let files = |dir: &Path| {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (entry.file_name(), fs::read(entry.path()).unwrap())
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let source_files = files(&source_artifacts);
    assert_eq!(source_files.len(), 9);
    assert_eq!(source_files, files(&artifacts));
    assert_eq!(fs::read(&database).unwrap(), model_bytes);
    assert_eq!(fs::read(&seal_path).unwrap(), seal_bytes);

    // Manufacturing uses each complete connector face, with end A at the
    // author's zeta terminal for both placements.
    let mut sheet = csv::Reader::from_path(artifacts.join("cable_schedule.csv")).unwrap();
    assert_eq!(
        sheet
            .headers()
            .unwrap()
            .iter()
            .collect::<Vec<_>>()
            .join(","),
        concat!(
            "manufactured_cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,",
            "strands,length_m,medium,a_label,b_label,a_rack,a_u,b_rack,b_u,a_faceplate,",
            "b_faceplate,computwin_manufacturing_companion",
        )
    );
    let rows = sheet.records().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 4);
    let mut labels = std::collections::BTreeSet::new();
    for (row, expected) in rows.iter().zip([
        "a_reverse,right,right/m0,left,left/m0,Mpo8,Mpo8,8,3,fiber",
        "access_a,server_a,server_a/nic0,left,left/uplink,LcDuplex,LcDuplex,2,1,fiber",
        "access_b,server_b,server_b/nic0,right,right/uplink,LcDuplex,LcDuplex,2,1,fiber",
        "z_forward,left,left/l0,right,right/l0,Mpo8,Mpo8,8,3,fiber",
    ]) {
        assert_eq!(row.iter().take(10).collect::<Vec<_>>().join(","), expected);
        let code = row[10].strip_suffix("-A").unwrap();
        assert!(!code.is_empty() && labels.insert(code));
        assert_eq!(row[11].strip_suffix("-B"), Some(code));
        assert_eq!(&row[18], "computwin.native-manufacturing.v1");
    }
    if let Some(retain) = std::env::var_os("COMPUTWIN_MANUFACTURING_COMPAT_OUTPUT") {
        copy_tree(&artifacts, &PathBuf::from(retain).join("mapped"));
    }

    let companion: Value =
        serde_json::from_slice(&fs::read(artifacts.join("manufacturing.v1.json")).unwrap())
            .unwrap();
    assert_eq!(companion["format"], "computwin.native-manufacturing.v1");
    let records = companion["parts"].as_object().unwrap();
    // RT-ARCH-1041: one record per authored part type, with the stored placement count; the two
    // placements of the part (one forward, one reversed) share it, because its map is spelled
    // relative to the cable.
    assert_eq!(records.len(), 1);
    let (term, record) = records.iter().next().unwrap();
    assert_eq!(record["placements"], 2);
    assert_eq!(companion["manufacturing_bom"].as_array().unwrap().len(), 1);
    assert_eq!(companion["manufacturing_bom"][0]["quantity"], 2);
    assert_eq!(
        companion["manufacturing_bom"][0]["terms"],
        serde_json::json!([term])
    );
    assert_eq!(record["specification_revision"], "1");
    assert_eq!(
        record["specification_id"],
        "configured.binary-shuffle-part.v1"
    );
    let strands = record["binary_map"]["strands"].as_array().unwrap();
    assert_eq!(strands.len(), 8);
    for (index, destination) in [1, 2, 0, 3, 5, 6, 4, 7].into_iter().enumerate() {
        assert_eq!(strands[index]["a"]["position"], index);
        assert_eq!(strands[index]["b"]["position"], destination);
    }
    // RT-ARCH-257: the decoder now lives at the CLI composition root. Recompute
    // each part digest independently from the engine's compact serialization
    // of the captured bound specification, so a decoder that changes the
    // canonical bytes (and so every published digest) cannot pass unnoticed.
    // RT-ARCH-1041: the specifications are read from the sealed term model's stored bindings.
    let seal =
        fabric_engine::model_store::Seal::from_json(&fs::read(artifacts.join(SEAL)).unwrap())
            .unwrap();
    let stored = fabric_engine::model_store::read_sealed(&artifacts.join(MODEL), &seal).unwrap();
    for owner in [term.as_str()] {
        let id = records[owner]["specification_id"].as_str().unwrap();
        let spec = stored
            .bindings
            .specifications
            .values()
            .find(|spec| spec["id"] == id)
            .unwrap_or_else(|| panic!("the stored bindings hold no specification {id}"));
        assert_eq!(
            records[owner]["specification_digest"],
            Value::String(
                hash(
                    &serde_json::to_vec(
                        &serde_json::from_value::<
                            fabric_verilog::specification::ComponentSpecification,
                        >(spec.clone())
                        .unwrap()
                    )
                    .unwrap()
                )
            ),
            "{owner}"
        );
    }
    let imported = outputs.path().join("imported.workspace");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/disabled/authoring-runtime")
        .arg("import-manufacturing")
        .arg(&artifacts)
        .arg("--workspace")
        .arg(&imported)
        .output()
        .unwrap());
    let reexport = outputs.path().join("reexport");
    ok(export(&imported, &reexport, false));
    for name in [
        "manufacturing.v1.json",
        MODEL,
        SEAL,
        "cable_schedule.csv",
        "bom.csv",
        "validated_materialized_bom.csv",
    ] {
        assert_eq!(
            fs::read(artifacts.join(name)).unwrap(),
            fs::read(reexport.join(name)).unwrap(),
            "{name}"
        );
    }
}

#[test]
fn reused_panel_part_survives_model_backed_manufacturing_roundtrip() {
    let source = project("designer-shuffle");
    let outputs = tempfile::tempdir().unwrap();
    let workspace = outputs.path().join("original.workspace");
    ok(cli()
        .arg("design")
        .arg(
            source
                .path()
                .join("examples/designs/designer-shuffle/design.v"),
        )
        .arg("--workspace")
        .arg(&workspace)
        .output()
        .unwrap());
    // On this small copy, expand the saved term rows as an independent oracle for the eight heights.
    let desired = workspace.join("desired");
    let seal = fabric_engine::model_store::Seal::from_json(
        &fs::read(desired.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let switches = fabric_engine::model_store::read_sealed(&desired.join("model.sqlite"), &seal)
        .unwrap()
        .fabric()
        .unwrap()
        .switches;
    let mut expected = vec![
        "rack/left_fabric".to_owned(),
        "rack/right_fabric".to_owned(),
    ];
    for index in 0..3 {
        for side in ["left", "right"] {
            expected.push(format!("rack/pairs[{index}]/{side}"));
        }
    }
    assert_eq!(expected.len(), 8);
    for owner in expected {
        let matches: Vec<_> = switches.iter().filter(|s| s.path == owner).collect();
        assert_eq!(matches.len(), 1, "exact authored owner {owner}");
        assert_eq!(
            matches[0].height_u,
            Some(1),
            "illustrative authored 1U: {owner}"
        );
    }
    drop(source);
    let artifacts = outputs.path().join("artifacts");
    let plain = outputs.path().join("plain-artifacts");
    ok(export(&workspace, &plain, false));
    assert!(!plain.join("manufacturing.v1.json").exists());
    assert!(fs::read_to_string(plain.join("cable_schedule.csv"))
        .unwrap()
        .starts_with("cable_id,"));
    if let Some(retain) = std::env::var_os("COMPUTWIN_MANUFACTURING_COMPAT_OUTPUT") {
        let retain = PathBuf::from(retain);
        copy_tree(&plain, &retain.join("plain"));
        copy_tree(&workspace, &retain.join("plain-workspace"));
    }
    ok(export(&workspace, &artifacts, true));
    let companion: Value =
        serde_json::from_slice(&fs::read(artifacts.join("manufacturing.v1.json")).unwrap())
            .unwrap();
    let records = companion["parts"].as_object().unwrap();
    // RT-ARCH-1041: one record per authored panel type; the two placements share it.
    assert_eq!(records.len(), 1);
    assert_eq!(companion["manufacturing_bom"].as_array().unwrap().len(), 1);
    assert_eq!(companion["manufacturing_bom"][0]["quantity"], 2);
    assert_eq!(
        companion["manufacturing_bom"][0]["terms"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for owner in records.keys().map(String::as_str) {
        assert_eq!(
            records[owner]["specification_id"],
            "configured.designer-shuffle-panel.v1"
        );
        assert_eq!(records[owner]["specification_revision"], "1");
        assert_eq!(
            records[owner]["panel"]["front"],
            serde_json::json!(["f0", "f1", "f2"])
        );
        assert_eq!(
            records[owner]["panel"]["back"],
            serde_json::json!(["b0", "b1", "b2"])
        );
        assert_eq!(
            records[owner]["panel"]["mapping"],
            serde_json::json!([1, 2, 0])
        );
    }
    // Even a fully resealed cable must agree with its bound specification.
    let forged = outputs.path().join("forged-panel");
    copy_tree(&artifacts, &forged);
    let changed = crate::common::lengthen_installed_cable(&forged.join(MODEL));
    reseal(&forged);
    ok(cli().arg("verify-artifacts").arg(&forged).output().unwrap());
    let rejected = outputs.path().join("forged-panel.workspace");
    let result = cli()
        .arg("import-manufacturing")
        .arg(&forged)
        .arg("--workspace")
        .arg(&rejected)
        .output()
        .unwrap();
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains(&format!(
            "saved cable type '{changed}' differs from its bound"
        )),
        "{error}"
    );
    assert!(!rejected.exists());
    let imported = outputs.path().join("imported.workspace");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/disabled/authoring-runtime")
        .arg("import-manufacturing")
        .arg(&artifacts)
        .arg("--workspace")
        .arg(&imported)
        .output()
        .unwrap());
    let reexport = outputs.path().join("reexport");
    ok(export(&imported, &reexport, true));
    for name in [
        "manufacturing.v1.json",
        "cable_schedule.csv",
        "bom.csv",
        "validated_materialized_bom.csv",
        "cable_assembly_schedule.csv",
    ] {
        assert_eq!(
            fs::read(artifacts.join(name)).unwrap(),
            fs::read(reexport.join(name)).unwrap(),
            "{name}"
        );
    }
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap()
}
/// Renew the physical model identity, companion digest and set manifest together.
fn reseal(root: &Path) {
    let bytes = read_bytes(&root.join(MODEL));
    let seal_path = root.join(SEAL);
    let mut seal = read_json(&seal_path);
    seal["sha256"] = Value::String(hash(&bytes).trim_start_matches("sha256:").to_owned());
    seal["model_id"] = Value::String(hash(&bytes));
    write_json(&seal_path, &seal);
    let companion_path = root.join("manufacturing.v1.json");
    let mut companion = read_json(&companion_path);
    companion["model_digest"] = Value::String(hash(&bytes));
    write_json(&companion_path, &companion);
    rehash_set(root);
}
fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn write_json(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}
fn hash(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(bytes))
}
// Deliberately repair byte commitments: import must still reject false semantics.
fn rehash_set(root: &Path) {
    let companion_path = root.join("manufacturing.v1.json");
    if companion_path.exists() {
        let mut companion = read_json(&companion_path);
        for (name, digest) in companion["projections"].as_object_mut().unwrap() {
            *digest = Value::String(hash(&fs::read(root.join(name)).unwrap()));
        }
        write_json(&companion_path, &companion);
    }
    let path = root.join("computwin-artifact-set.v1.json");
    let mut manifest = read_json(&path);
    for entry in manifest["entries"].as_array_mut().unwrap() {
        let bytes = fs::read(root.join(entry["relative_path"].as_str().unwrap())).unwrap();
        entry["digest"] = Value::String(hash(&bytes));
        entry["size_bytes"] = Value::from(bytes.len());
    }
    write_json(&path, &manifest);
}

#[test]
fn coherently_rehashed_manufacturing_forgeries_and_partial_sets_fail_before_import() {
    let source = project("binary-cable-shuffle");
    let outputs = tempfile::tempdir().unwrap();
    let workspace = outputs.path().join("original.workspace");
    ok(cli()
        .arg("design")
        .arg(
            source
                .path()
                .join("examples/designs/binary-cable-shuffle/design.v"),
        )
        .arg("--workspace")
        .arg(&workspace)
        .output()
        .unwrap());
    let artifacts = outputs.path().join("artifacts");
    ok(export(&workspace, &artifacts, false));
    for mutation in [
        "schema_relabel",
        "revision",
        "map",
        "missing_owner",
        "extra_owner",
        "placements",
        "csv_changed",
        "csv_without_companion_change",
        "extra_manifested_projection",
        "csv_removed_row",
        "csv_extra_row",
        "bom",
        "missing_companion",
        "missing_projection",
        "extra_file",
        "format",
        "authority",
    ] {
        let forged = outputs.path().join(mutation);
        copy_tree(&artifacts, &forged);
        let companion_path = forged.join("manufacturing.v1.json");
        let mut companion = read_json(&companion_path);
        let term = companion["parts"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        match mutation {
            "revision" => companion["parts"][&term]["specification_revision"] = Value::from("2"),
            "map" => {
                companion["parts"][&term]["binary_map"]["strands"][0]["b"]["position"] =
                    Value::from(2)
            }
            "missing_owner" => {
                companion["parts"].as_object_mut().unwrap().remove(&term);
            }
            "extra_owner" => companion["parts"]["invented"] = companion["parts"][&term].clone(),
            "placements" => companion["parts"][&term]["placements"] = Value::from(3),
            "format" => companion["format"] = Value::from("racktwin.native-manufacturing.v99"),
            "authority" => {
                let path = forged.join("authority.json");
                let mut authority = read_json(&path);
                authority["evidence_level"] = Value::from("checked");
                write_json(&path, &authority);
            }
            "csv_changed"
            | "csv_without_companion_change"
            | "csv_removed_row"
            | "csv_extra_row"
            | "bom" => {
                let file = if mutation == "bom" {
                    "bom.csv"
                } else {
                    "cable_schedule.csv"
                };
                let mut rows: Vec<String> = fs::read_to_string(forged.join(file))
                    .unwrap()
                    .lines()
                    .map(str::to_owned)
                    .collect();
                assert!(rows.len() > 1);
                match mutation {
                    "csv_removed_row" => {
                        rows.pop();
                    }
                    "csv_extra_row" => rows.push(rows[1].clone()),
                    _ => rows[1].push_str(",forged"),
                }
                fs::write(forged.join(file), format!("{}\n", rows.join("\n"))).unwrap();
            }
            "missing_companion"
            | "missing_projection"
            | "extra_manifested_projection"
            | "schema_relabel" => {}
            "extra_file" => {
                fs::write(forged.join("extra.csv"), b"invented\n").unwrap();
            }
            _ => unreachable!(),
        }
        write_json(&companion_path, &companion);
        rehash_set(&forged);
        if mutation == "schema_relabel" {
            // Valid registered family and unchanged bytes/digests, but the
            // ordinary projection cannot claim this versioned manufacturing contract.
            let path = forged.join("computwin-artifact-set.v1.json");
            let mut manifest = read_json(&path);
            let entry = manifest["entries"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|e| e["relative_path"] == "cable_schedule.csv")
                .unwrap();
            entry["schema_kind"] = Value::from(fabric_artifacts::CABLE_SCHEDULE_SCHEMA_KIND);
            write_json(&path, &manifest);
        }
        if mutation == "csv_without_companion_change" {
            // Keep the correct source companion unchanged while coherently
            // rehashing only the edited row file in the outer manifest.
            fs::copy(artifacts.join("manufacturing.v1.json"), &companion_path).unwrap();
            let path = forged.join("computwin-artifact-set.v1.json");
            let mut manifest = read_json(&path);
            let bytes = fs::read(&companion_path).unwrap();
            let entry = manifest["entries"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|e| e["relative_path"] == "manufacturing.v1.json")
                .unwrap();
            entry["digest"] = Value::String(hash(&bytes));
            entry["size_bytes"] = Value::from(bytes.len());
            write_json(&path, &manifest);
        }
        if mutation == "extra_manifested_projection" {
            let bytes = b"unexpected,projection\n";
            fs::write(forged.join("cable_labels.csv"), bytes).unwrap();
            let path = forged.join("computwin-artifact-set.v1.json");
            let mut manifest = read_json(&path);
            let mut entry = manifest["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["relative_path"] == "cable_schedule.csv")
                .unwrap()
                .clone();
            entry["relative_path"] = Value::from("cable_labels.csv");
            entry["schema_kind"] = Value::from(fabric_artifacts::CABLE_LABELS_SCHEMA_KIND);
            entry["digest"] = Value::String(hash(bytes));
            entry["size_bytes"] = Value::from(bytes.len());
            let entries = manifest["entries"].as_array_mut().unwrap();
            entries.push(entry);
            entries.sort_by(|a, b| {
                a["relative_path"]
                    .as_str()
                    .unwrap()
                    .cmp(b["relative_path"].as_str().unwrap())
            });
            write_json(&path, &manifest);
        }
        if mutation == "missing_companion" || mutation == "missing_projection" {
            let name = if mutation == "missing_companion" {
                "manufacturing.v1.json"
            } else {
                "bom.csv"
            };
            fs::remove_file(forged.join(name)).unwrap();
            let path = forged.join("computwin-artifact-set.v1.json");
            let mut manifest = read_json(&path);
            manifest["entries"]
                .as_array_mut()
                .unwrap()
                .retain(|entry| entry["relative_path"] != name);
            write_json(&path, &manifest);
        }
        if !matches!(
            mutation,
            "extra_file" | "missing_companion" | "missing_projection"
        ) {
            ok(cli().arg("verify-artifacts").arg(&forged).output().unwrap());
        }
        let imported = outputs.path().join(format!("{mutation}.workspace"));
        let result = cli()
            .env("COMPUTWIN_YOSYS", "/disabled/authoring-runtime")
            .arg("import-manufacturing")
            .arg(&forged)
            .arg("--workspace")
            .arg(&imported)
            .output()
            .unwrap();
        assert!(!result.status.success(), "admitted {mutation}");
        assert!(!imported.exists(), "published workspace for {mutation}");
    }
    let checked = outputs.path().join("checked.workspace");
    assert!(!cli()
        .arg("import-manufacturing")
        .arg(&artifacts)
        .arg("--workspace")
        .arg(&checked)
        .arg("--require-checked")
        .output()
        .unwrap()
        .status
        .success());
    assert!(!checked.exists());
}

/// One test for the four manufacturing families: each schema kind v1 is
/// verified, and any other kind is rejected with the common message.
#[test]
fn manufacturing_schema_kinds_v1_are_read_and_any_other_is_rejected() {
    use fabric_artifacts::{
        verify_artifact_set, ArtifactSetExpectations, ARTIFACT_SET_MANIFEST_NAME,
        MANUFACTURING_CABLE_SCHEDULE_SCHEMA_KIND, MANUFACTURING_COMPANION_FORMAT,
        MANUFACTURING_NATIVE_MODEL_INTEGRITY_SCHEMA_KIND, MANUFACTURING_NATIVE_MODEL_SCHEMA_KIND,
    };
    let families = [
        (
            "cable_schedule.csv",
            MANUFACTURING_CABLE_SCHEDULE_SCHEMA_KIND,
            "computwin.manufacturing-cable-schedule.projection.v1",
        ),
        (
            MODEL,
            MANUFACTURING_NATIVE_MODEL_SCHEMA_KIND,
            "computwin.manufacturing-term-model.v1",
        ),
        (
            SEAL,
            MANUFACTURING_NATIVE_MODEL_INTEGRITY_SCHEMA_KIND,
            "computwin.manufacturing-term-model-seal.v1",
        ),
        (
            "manufacturing.v1.json",
            MANUFACTURING_COMPANION_FORMAT,
            "computwin.native-manufacturing.v1",
        ),
    ];
    let source = project("binary-cable-shuffle");
    let outputs = tempfile::tempdir().unwrap();
    let workspace = outputs.path().join("original.workspace");
    ok(cli()
        .arg("design")
        .arg(
            source
                .path()
                .join("examples/designs/binary-cable-shuffle/design.v"),
        )
        .arg("--workspace")
        .arg(&workspace)
        .output()
        .unwrap());
    drop(source);
    let artifacts = outputs.path().join("artifacts");
    ok(export(&workspace, &artifacts, false));
    verify_artifact_set(&artifacts, &ArtifactSetExpectations::default())
        .expect("manufacturing set with every v1 schema kind");
    let csv = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let header = csv.lines().next().unwrap();
    assert!(
        header.ends_with(",computwin_manufacturing_companion"),
        "{header}"
    );
    let companion: Value =
        serde_json::from_slice(&fs::read(artifacts.join("manufacturing.v1.json")).unwrap())
            .unwrap();
    assert_eq!(companion["format"], MANUFACTURING_COMPANION_FORMAT);

    let manifest_path = artifacts.join(ARTIFACT_SET_MANIFEST_NAME);
    let pristine = read_json(&manifest_path);
    for (path, constant, accepted) in families {
        assert_eq!(constant, accepted);
        let entry = pristine["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["relative_path"] == path)
            .unwrap_or_else(|| panic!("{path} entry"));
        assert_eq!(entry["schema_kind"], accepted, "{path}");
        let versioned = accepted.replace(".v1", ".v2");
        let racktwin = accepted.replace("computwin.", "racktwin.");
        for other in [versioned.as_str(), racktwin.as_str(), ""] {
            let mut tampered = pristine.clone();
            tampered["entries"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|entry| entry["relative_path"] == path)
                .unwrap()["schema_kind"] = Value::from(other);
            write_json(&manifest_path, &tampered);
            let error = verify_artifact_set(&artifacts, &ArtifactSetExpectations::default())
                .expect_err("another schema kind must be rejected");
            let expected =
                format!("unsupported artifact {path} format: found {other}, accepted {accepted}");
            assert!(
                format!("{error:#}").contains(&expected),
                "{path} as {other:?}: {error:#}"
            );
        }
        write_json(&manifest_path, &pristine);
        verify_artifact_set(&artifacts, &ArtifactSetExpectations::default())
            .unwrap_or_else(|error| panic!("restored manifest: {error:#}"));
    }
}

#[test]
fn grouped_panel_manufacturing_profile_rejects_before_publication() {
    let source = project("lane-diversity-800g-2xmpo8");
    let outputs = tempfile::tempdir().unwrap();
    let workspace = outputs.path().join("original.workspace");
    ok(cli()
        .arg("design")
        .arg(
            source
                .path()
                .join("examples/designs/lane-diversity-800g-2xmpo8/design.v"),
        )
        .arg("--workspace")
        .arg(&workspace)
        .output()
        .unwrap());
    let artifacts = outputs.path().join("artifacts");
    let result = export(&workspace, &artifacts, true);
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("manufacturing") && error.contains("grouped"),
        "{error}"
    );
    assert!(!artifacts.exists());
}

fn exported_binary_shuffle(outputs: &Path) -> PathBuf {
    let source = project("binary-cable-shuffle");
    let workspace = outputs.join("original.workspace");
    ok(cli()
        .arg("design")
        .arg(
            source
                .path()
                .join("examples/designs/binary-cable-shuffle/design.v"),
        )
        .arg("--workspace")
        .arg(&workspace)
        .output()
        .unwrap());
    let artifacts = outputs.join("artifacts");
    ok(export(&workspace, &artifacts, true));
    artifacts
}

/// RT-ARCH-1041: the bundle holds `model.sqlite` and its seal, bound by digest; no flat snapshot.
#[test]
fn the_bundle_carries_the_sealed_term_model_and_no_flat_snapshot() {
    let outputs = tempfile::tempdir().unwrap();
    let artifacts = exported_binary_shuffle(outputs.path());
    assert!(artifacts.join(MODEL).is_file());
    assert!(artifacts.join(SEAL).is_file());
    assert!(!artifacts.join(FLAT_MODEL).exists());
    assert!(!artifacts.join(FLAT_SEAL).exists());
    let seal_file = read_json(&artifacts.join(SEAL));
    assert_eq!(
        seal_file["sha256"].as_str().unwrap(),
        hash(&read_bytes(&artifacts.join(MODEL))).trim_start_matches("sha256:")
    );
    let companion = read_json(&artifacts.join("manufacturing.v1.json"));
    assert_eq!(
        companion["model_digest"].as_str().unwrap(),
        hash(&read_bytes(&artifacts.join(MODEL)))
    );
    let seal =
        fabric_engine::model_store::Seal::from_json(&read_bytes(&artifacts.join(SEAL))).unwrap();
    fabric_engine::model_store::read_sealed(&artifacts.join(MODEL), &seal).unwrap();
}

/// RT-ARCH-1041: a tampered model file, seal or projection is refused by name, and no workspace
/// is written.
#[test]
fn a_tampered_term_model_seal_or_projection_is_refused_by_name() {
    let outputs = tempfile::tempdir().unwrap();
    let artifacts = exported_binary_shuffle(outputs.path());
    for mutation in ["model_row_resealed", "seal_model_id", "projection"] {
        let forged = outputs.path().join(mutation);
        copy_tree(&artifacts, &forged);
        let expected = match mutation {
            "model_row_resealed" => {
                let changed = crate::common::lengthen_installed_cable(&forged.join(MODEL));
                reseal(&forged);
                format!("saved cable type '{changed}' differs from its bound")
            }
            "seal_model_id" => {
                let seal_path = forged.join(SEAL);
                let mut seal = read_json(&seal_path);
                seal["model_id"] = Value::String(format!("sha256:{}", "0".repeat(64)));
                write_json(&seal_path, &seal);
                rehash_set(&forged);
                "system model integrity mismatch".to_owned()
            }
            _ => {
                let path = forged.join("cable_schedule.csv");
                let mut text = fs::read_to_string(&path).unwrap();
                text.push_str("invented\n");
                fs::write(&path, text).unwrap();
                rehash_set(&forged);
                "manufacturing artifact cable_schedule.csv differs from its complete source-derived projection".to_owned()
            }
        };
        let workspace = outputs.path().join(format!("{mutation}.workspace"));
        let result = cli()
            .arg("import-manufacturing")
            .arg(&forged)
            .arg("--workspace")
            .arg(&workspace)
            .output()
            .unwrap();
        assert!(!result.status.success(), "{mutation}");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains(&expected), "{mutation}: {error}");
        assert!(!workspace.exists(), "{mutation}");
    }
}

/// RT-ARCH-1041 law 1: the production code of the bundle names no flat reader. The flat counter
/// lives in the CLI's process, so this checks the source that export and import run.
#[test]
fn the_manufacturing_bundle_code_holds_no_flat_reader() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in [
        "crates/fabric-artifacts/src/manufacturing.rs",
        "crates/fabric-cli/src/native_manufacturing.rs",
    ] {
        let text = fs::read_to_string(root.join(file)).unwrap();
        let production = text.split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "SystemModel",
            "verilog_persistence",
            "flat_view",
            "require_flat_model",
            "expansion_budget",
            "within_bound",
            "FabricDef",
        ] {
            assert!(
                !production.contains(forbidden),
                "{file} still names {forbidden}"
            );
        }
    }
}
