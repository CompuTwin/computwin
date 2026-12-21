use serde_json::Value;
use std::{fs, path::Path};

fn inspect(path: &Path, expected: &Value) {
    crate::common::assert_physical_archive_matches_document(path, expected);
}

#[test]
fn source_inspect_places_scoped_bandwidth_from_terms_at_both_budgets() {
    let stage = tempfile::tempdir().unwrap();
    let repo = crate::common::workspace_root();
    let originals = repo.join("examples/designs");
    let copies = stage.path().join("examples/designs");
    fs::create_dir_all(&copies).unwrap();
    for directory in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(repo.join(directory), stage.path().join(directory)).unwrap();
    }
    for (name, pins, scopes) in [("lane-shuffle-800g", 144, 8), ("striped-row-800g", 384, 16)] {
        let project = copies.join(name);
        fs::create_dir(&project).unwrap();
        for input in ["design.v", "design.json", "components.v", "constraints.tcl"] {
            fs::copy(originals.join(name).join(input), project.join(input)).unwrap();
        }
        let design = project.join("design.v");
        let manifest = project.join("design.json");
        let (_archive, seal, stored) = crate::common::build_physical_archive(&design);
        assert!(stored.instances > 1);

        let expected = crate::common::physical_archive_document(&stored);
        let bandwidth = expected["bandwidth_constraints"].as_array().unwrap();
        let (mut actual_scopes, mut actual_pins) = (0usize, 0usize);
        for entry in bandwidth {
            let count: usize = entry["count"].as_str().unwrap().parse().unwrap();
            actual_scopes += count
                * entry["fact"]["membership"]["scopes"]
                    .as_object()
                    .unwrap()
                    .len();
            actual_pins += count
                * entry["fact"]["membership"]["pins"]
                    .as_object()
                    .unwrap()
                    .len();
        }
        assert_eq!(actual_pins, pins, "{name}");
        assert_eq!(actual_scopes, scopes, "{name}");
        inspect(&design, &expected);
        inspect(&manifest, &expected);
        crate::common::assert_source_anchor_rebuilds(&manifest, &seal);
    }
}
