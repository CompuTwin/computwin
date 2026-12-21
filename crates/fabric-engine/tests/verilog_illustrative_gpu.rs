#![cfg(feature = "verilog")]
//! Shipped illustrative GPU facts remain independent of the unknown baseline.
use std::{collections::BTreeMap, fs, path::Path};

fn copy_tree(source: &Path, target: &Path) {
    fs::create_dir_all(target).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = target.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn build_fabric(
    entry: &Path,
) -> (
    fabric_model::FabricDef,
    tempfile::TempDir,
    fabric_engine::model_store::Seal,
) {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    (stored.fabric().unwrap(), archive, built.seal)
}

fn records(
    fabric: &fabric_model::FabricDef,
) -> BTreeMap<(String, String), (Option<u64>, Option<u64>)> {
    let mut records = BTreeMap::new();
    for instance in &fabric.internal_topology.as_ref().unwrap().instances {
        for component in &instance.topology.components {
            if component.kind == fabric_model::internal_topology::ComponentKind::GpuPackage {
                assert!(records
                    .insert(
                        (instance.owner_path.clone(), component.id.clone()),
                        (component.capacity_bytes, component.configured_cuda_ordinal)
                    )
                    .is_none());
            }
        }
    }
    records
}

#[test]
fn shipped_illustrative_gpu_project_preserves_known_facts_and_unknown_baseline() {
    use sha2::{Digest, Sha256};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let project = root.join("examples/designs/rack-to-chip-illustrative-gpu");
    assert!(
        project.join("design.json").is_file(),
        "missing shipped native illustrative GPU project"
    );
    let originals = [
        "examples/designs/rack-to-chip/design.v",
        "libraries/devices/rack_components.v",
        "libraries/topologies/rack.v",
        "specifications/illustrative.json",
        "examples/designs/fill-in-gpu-node/design.v",
    ];
    let hashes: Vec<_> = originals
        .iter()
        .map(|path| Sha256::digest(fs::read(root.join(path)).unwrap()))
        .collect();
    let (baseline_fabric, _baseline_dir, _) =
        build_fabric(&root.join("examples/designs/rack-to-chip/design.v"));
    let dir = tempfile::tempdir().unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    for field in ["sources", "specifications", "constraints", "library_dirs"] {
        let mut copied = Vec::new();
        for (index, value) in manifest[field].as_array().unwrap().iter().enumerate() {
            let input = project.join(value.as_str().unwrap());
            let name = format!("{field}{index}");
            if input.is_dir() {
                copy_tree(&input, &dir.path().join(&name));
            } else {
                fs::copy(input, dir.path().join(&name)).unwrap();
            }
            copied.push(serde_json::Value::from(name));
        }
        manifest[field] = copied.into();
    }
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let entry = dir.path().join("design.json");
    let (model_fabric, model_archive, model_seal) = build_fabric(&entry);
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = fabric_engine::model_store::physical::rebuild_matching(
        &entry,
        replay_dir.path(),
        fabric_model::optical::ConstraintMode::Strict,
        &model_seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, model_seal.model_id);
    assert_eq!(replayed.sha256, model_seal.sha256);
    let mut expected = BTreeMap::new();
    let mut unknown = BTreeMap::new();
    for server in 4..8 {
        for socket in 0..2 {
            let key = (
                format!("rack/servers[{server}]/host"),
                format!("hardware/sockets[{socket}]/socket/with_gpu/gpu"),
            );
            expected.insert(
                key.clone(),
                (
                    Some([40_u64, 80][socket] * 1024 * 1024 * 1024),
                    Some(socket as u64),
                ),
            );
            unknown.insert(key, (None, None));
        }
    }
    assert_eq!(records(&baseline_fabric), unknown);
    assert_eq!(records(&model_fabric), expected);
    assert_eq!(model_fabric.computes.len(), 8);
    assert_eq!(model_fabric.connections.len(), 24);
    assert_eq!(
        serde_json::to_value(&model_fabric.connections).unwrap(),
        serde_json::to_value(&baseline_fabric.connections).unwrap()
    );
    for server in 0..8 {
        let owner = format!("rack/servers[{server}]/host");
        assert_eq!(
            model_fabric.device_hardware_facts[&owner].configured_gpu_count,
            Some(if server < 4 { 0 } else { 2 })
        );
    }
    drop(model_fabric);
    dir.close().unwrap();
    let (_, reopened_db) =
        fabric_engine::model_store::physical::open_archive(model_archive.path()).unwrap();
    let reopened = fabric_engine::model_store::physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_eq!(records(&reopened), expected);
    for (index, original) in originals.iter().enumerate() {
        assert_eq!(
            Sha256::digest(fs::read(root.join(original)).unwrap()),
            hashes[index],
            "original source changed: {original}"
        );
    }
}
