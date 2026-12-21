use fabric_verilog::project::Project;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use tempfile::TempDir;

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn write(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
}

fn locked_project() -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let generator = b"raise RuntimeError('normal build must never execute this generator')\n";
    let input = br#"{"mapping":[1,0]}"#;
    let output = b"generated immutable part bytes\n";
    write(&root.join("generator.py"), generator);
    write(&root.join("input.json"), input);
    write(&root.join("output.bin"), output);
    write(&root.join("design.v"), b"module design; endmodule\n");
    let lock = json!({
        "format": "computwin.offline-generation-lock.v1",
        "runtime_contract": "test runtime; never invoked",
        "generator": {"path": "generator.py", "sha256": sha256(generator)},
        "mapping_source": "explicit",
        "inputs": {"input.json": sha256(input)},
        "outputs": {"output.bin": sha256(output)},
        "admission": "Normal build and captured reopen hash-check declared bytes without executing the generator"
    });
    write(
        &root.join("generation.lock.json"),
        &serde_json::to_vec_pretty(&lock).unwrap(),
    );
    write(
        &root.join("design.json"),
        &serde_json::to_vec_pretty(&json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v"],
            "generation_locks": [{"path": "generation.lock.json", "root": "."}]
        }))
        .unwrap(),
    );
    directory
}

#[test]
fn normal_project_admits_declared_generation_lock_without_executing_generator() {
    let directory = locked_project();
    let root = directory.path();

    let project = Project::load(root.join("design.json"))
        .expect("normal project load must admit and bind the declared lock");
    let supporting = project.supporting_inputs().unwrap();
    for path in [
        "design.json",
        "generation.lock.json",
        "generator.py",
        "input.json",
        "output.bin",
    ] {
        let canonical = root.join(path).canonicalize().unwrap();
        assert_eq!(
            supporting
                .iter()
                .filter(|found| **found == canonical)
                .count(),
            1,
            "supporting evidence must contain {path} exactly once"
        );
    }
    assert!(!root.join("EXECUTED").exists());
}

#[test]
fn absent_or_empty_lock_list_preserves_map_free_manifest_shape() {
    for explicit_empty in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        write(&root.join("design.v"), b"module design; endmodule\n");
        let mut manifest = json!({
            "format":"computwin.design.v1", "top":"design", "sources":["design.v"]
        });
        if explicit_empty {
            manifest["generation_locks"] = json!([]);
        }
        write(
            &root.join("design.json"),
            &serde_json::to_vec(&manifest).unwrap(),
        );
        let project = Project::load(root.join("design.json")).unwrap();
        let serialized = serde_json::to_value(&project.manifest).unwrap();
        assert!(serialized.get("generation_locks").is_none());
    }
}

#[test]
fn changed_members_missing_paths_and_invalid_lock_shapes_fail_closed() {
    for member in ["generator.py", "input.json", "output.bin"] {
        let directory = locked_project();
        fs::OpenOptions::new()
            .append(true)
            .open(directory.path().join(member))
            .unwrap();
        write(&directory.path().join(member), b"stale bytes");
        let error = Project::load(directory.path().join("design.json"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("digest differs"), "{member}: {error}");
    }

    let directory = locked_project();
    fs::remove_file(directory.path().join("input.json")).unwrap();
    assert!(Project::load(directory.path().join("design.json")).is_err());

    for mutation in 0..7 {
        let directory = locked_project();
        let path = directory.path().join("generation.lock.json");
        let mut lock: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        match mutation {
            0 => lock["generator"]["path"] = json!("../generator.py"),
            1 => lock["generator"]["path"] = json!("/generator.py"),
            2 => lock["generator"]["sha256"] = json!("bad"),
            3 => lock["invented"] = json!(true),
            4 => lock["inputs"] = json!({"generator.py": "0".repeat(64)}),
            5 => lock["outputs"] = json!({}),
            6 => lock["admission"] = json!(""),
            _ => unreachable!(),
        }
        write(&path, &serde_json::to_vec(&lock).unwrap());
        assert!(
            Project::load(directory.path().join("design.json")).is_err(),
            "accepted lock mutation {mutation}"
        );
    }

    let directory = locked_project();
    let path = directory.path().join("generation.lock.json");
    let text = String::from_utf8(fs::read(&path).unwrap()).unwrap();
    let duplicate = text.replacen(
        "\"mapping_source\": \"explicit\"",
        "\"mapping_source\": \"wrong\", \"mapping_source\": \"explicit\"",
        1,
    );
    write(&path, duplicate.as_bytes());
    assert!(Project::load(directory.path().join("design.json")).is_err());

    for declaration in [
        json!({"path":"../generation.lock.json","root":"."}),
        json!({"path":"generation.lock.json","root":"/"}),
    ] {
        let directory = locked_project();
        let path = directory.path().join("design.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        manifest["generation_locks"] = json!([declaration]);
        write(&path, &serde_json::to_vec(&manifest).unwrap());
        assert!(Project::load(&path).is_err());
    }
}

#[test]
fn post_load_changes_are_rejected_by_both_rechecks() {
    let directory = locked_project();
    let project = Project::load(directory.path().join("design.json")).unwrap();
    let lock = directory.path().join("generation.lock.json");
    fs::OpenOptions::new().append(true).open(&lock).unwrap();
    let mut bytes = fs::read(&lock).unwrap();
    bytes.push(b'\n');
    write(&lock, &bytes);
    assert!(project.supporting_inputs().is_err());
    assert!(project.verify_configuration().is_err());
}

#[cfg(unix)]
#[test]
fn filesystem_aliases_are_rejected_consistently() {
    use std::os::unix::fs::symlink;
    let directory = locked_project();
    let root = directory.path();
    fs::rename(root.join("generator.py"), root.join("real-generator.py")).unwrap();
    symlink("real-generator.py", root.join("generator.py")).unwrap();
    let error = Project::load(root.join("design.json"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("symlink alias"), "{error}");
}
