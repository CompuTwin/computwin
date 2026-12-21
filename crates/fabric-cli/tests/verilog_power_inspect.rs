use crate::verilog_topology_scope_inspect::inspect;
use fabric_engine::model_store::{self, physical};
use serde_json::{json, Value};
use std::fs;

#[test]
fn source_inspect_replays_explicit_and_set_power_budget_members() {
    let stage = tempfile::tempdir().unwrap();
    let workspace = crate::common::workspace_root();
    let originals = workspace.join("examples/designs");
    let copies = stage.path().join("examples/designs");
    fs::create_dir_all(&copies).unwrap();
    std::os::unix::fs::symlink(workspace.join("libraries"), stage.path().join("libraries"))
        .unwrap();
    for (name, scopes) in [("datacenter", 1u64), ("dual-rail-clos", 10u64)] {
        let project = copies.join(name);
        fs::create_dir(&project).unwrap();
        for input in [
            "design.v",
            "design.json",
            "specifications.json",
            "constraints.tcl",
            "constraints-contract.tcl",
            "components.v",
            "parts.v",
            "devices.v",
        ] {
            let source = originals.join(name).join(input);
            if source.is_file() {
                fs::copy(source, project.join(input)).unwrap();
            }
        }
        let design = project.join("design.v");
        let manifest = project.join("design.json");
        let mut config: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        if name == "datacenter" {
            config["parameters"]["COMPUTE_RACKS"] = json!(24);
            fs::write(&manifest, serde_json::to_vec(&config).unwrap()).unwrap();
        }
        let (archive, seal, stored) = crate::common::build_physical_archive(&design);
        assert!(stored.instances > 1);
        let fact = &stored.producer["power_budget_membership"];
        let contains_set = !fact["nodes"].as_object().unwrap().is_empty();
        assert_eq!(contains_set, name == "datacenter");

        let expected = crate::common::physical_archive_document(&stored);
        let power = &expected["power_budgets"];
        let total_scopes: u64 = power["assessments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.get("placements").and_then(|v| v.as_u64()).unwrap_or(1))
            .sum();
        assert_eq!(total_scopes, scopes, "{name}");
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
                "update assessment set result = json_set(
                     result,
                     '$.assessments[0].used_milliwatts',
                     json_extract(result, '$.assessments[0].used_milliwatts') + 1
                 ) where name = 'power_budgets'",
                [],
            )
            .unwrap();
        assert_eq!(changed, 1);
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
