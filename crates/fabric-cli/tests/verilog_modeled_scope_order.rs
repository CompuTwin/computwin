use serde_json::Value;
use std::{fs, path::Path};

fn modeled_scope_ids(document: &Value) -> Vec<&str> {
    document["hierarchy_context"]["modeled_scopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scope| scope["local_id"].as_str().unwrap())
        .collect()
}

fn inspect(path: &Path, expected: &Value) {
    let stored = crate::common::assert_physical_archive_matches_document(path, expected);
    let hc = fabric_engine::term_graph::producer_fact(&stored, "hierarchy_context")
        .unwrap()
        .unwrap();
    let actual = serde_json::json!({"hierarchy_context": hc});
    assert_eq!(
        modeled_scope_ids(&actual),
        modeled_scope_ids(expected),
        "modeled_scopes must follow the flat elaborated cell order"
    );
}

#[test]
fn source_inspect_keeps_flat_modeled_scope_order_at_both_budgets() {
    let stage = tempfile::tempdir().unwrap();
    let original = crate::common::workspace_root().join("examples/designs/oriented-frames");
    for variant in ["stock", "escaped"] {
        let project = stage.path().join(variant);
        fs::create_dir(&project).unwrap();
        for name in [
            "design.json",
            "design.v",
            "components.v",
            "specifications.json",
            "constraints.tcl",
        ] {
            fs::copy(original.join(name), project.join(name)).unwrap();
        }
        let design = project.join("design.v");
        let manifest = project.join("design.json");
        if variant == "escaped" {
            let original = fs::read_to_string(&design).unwrap();
            let needle = "od_core core(.p(ports));";
            assert_eq!(original.matches(needle).count(), 1);
            fs::write(
                &design,
                original.replace(needle, r"od_core \faces{core (.p(ports));"),
            )
            .unwrap();
        }
        let (_archive, seal, stored) = crate::common::build_physical_archive(&design);
        assert!(stored.instances > 1);
        let expected = crate::common::physical_archive_document(&stored);
        assert_eq!(
            expected["hierarchy_context"]["format"],
            "computwin.native-hierarchy-context.v1"
        );
        let order = modeled_scope_ids(&expected);
        assert_eq!(order.len(), 98);
        let first = |name| order.iter().position(|scope| *scope == name).unwrap();
        assert!(first("faces[10].pod") < first("faces[1].pod"));
        let core = if variant == "stock" {
            "core"
        } else {
            "faces{core"
        };
        if variant == "stock" {
            assert_eq!(first(core), 0);
        } else {
            // The raw brace follows the generate bracket. The escaped public path sorts earlier.
            assert_eq!(first(core), 96);
        }
        inspect(&design, &expected);
        inspect(&manifest, &expected);
        crate::common::assert_source_anchor_rebuilds(&manifest, &seal);
    }
}
