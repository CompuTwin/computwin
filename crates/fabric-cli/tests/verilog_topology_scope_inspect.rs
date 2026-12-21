use fabric_engine::model_store::{self, physical};
use serde_json::{json, Value};
use std::{fs, path::Path};

pub(super) fn inspect(input: &Path, expected: &Value) {
    crate::common::assert_physical_archive_matches_document(input, expected);
}

#[test]
fn source_inspect_keeps_typed_topology_scope_roles_and_owners() {
    let stage = tempfile::tempdir().unwrap();
    let workspace = crate::common::workspace_root();
    let originals = workspace.join("examples/designs");
    let copies = stage.path().join("examples/designs");
    fs::create_dir_all(&copies).unwrap();
    for directory in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(workspace.join(directory), stage.path().join(directory))
            .unwrap();
    }
    for (name, role, count) in [
        ("dragonfly-source", "dragonfly_group", 4),
        ("showcase-cm-2", "hypercube_node", 8),
    ] {
        let project = copies.join(name);
        fs::create_dir(&project).unwrap();
        for input in ["design.v", "design.json", "constraints.tcl", "scope.json"] {
            let source = originals.join(name).join(input);
            if source.is_file() {
                fs::copy(source, project.join(input)).unwrap();
            }
        }
        let design = project.join("design.v");
        let manifest = project.join("design.json");
        let mut config: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        if name == "showcase-cm-2" {
            config["parameters"]["DIMENSIONS"] = json!(3);
            fs::write(&manifest, serde_json::to_vec(&config).unwrap()).unwrap();
        }
        let (archive, seal, stored) = crate::common::build_physical_archive(&design);
        assert!(stored.instances > 1);

        let expected = crate::common::physical_archive_document(&stored);
        let scopes = expected["fabric"]["topology_scopes"].as_object().unwrap();
        assert_eq!(scopes.len(), count, "{name}");
        let hierarchy = expected["fabric"]["graph_hierarchy"].as_array().unwrap();
        for (path, resolved_role) in scopes {
            assert_eq!(resolved_role, role, "{path}");
            assert!(hierarchy
                .iter()
                .any(|node| { node["path"] == path.as_str() && node["kind"] == "topology_scope" }));
        }
        inspect(&design, &expected);
        inspect(&manifest, &expected);
        crate::common::assert_source_anchor_rebuilds(&manifest, &seal);

        let forged_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(forged_dir.path().join("trust")).unwrap();
        let forged_db = forged_dir.path().join(model_store::MODEL_FILE);
        fs::copy(archive.path().join(model_store::MODEL_FILE), &forged_db).unwrap();
        let db = rusqlite::Connection::open(&forged_db).unwrap();
        let changed = db
            .execute(
                "update physical_fact set value = '\"torus_group\"' where collection = 'topology_scopes'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
        drop(db);
        let forged_seal = physical::seal(&forged_db).unwrap();
        fs::write(
            forged_dir.path().join(model_store::SEAL_FILE),
            forged_seal.to_json().unwrap(),
        )
        .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let error =
            physical::rebuild_matching(&manifest, scratch.path(), Default::default(), &forged_seal)
                .unwrap_err();
        assert!(
            error.to_string().contains("not built from these sources"),
            "{error:#}"
        );
    }
}
