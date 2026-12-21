#![cfg(feature = "verilog")]
use std::{fs, path::PathBuf};

fn fixture(script: Option<&str>) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), directory.path().join(name)).unwrap();
    }
    if let Some(script) = script {
        let file = directory.path().join("design.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        manifest["constraints"] = serde_json::json!(["order.tcl"]);
        fs::write(file, serde_json::to_vec(&manifest).unwrap()).unwrap();
        fs::write(directory.path().join("order.tcl"), script).unwrap();
    }
    directory
}

fn build_order(
    dir: &tempfile::TempDir,
) -> anyhow::Result<(
    tempfile::TempDir,
    fabric_engine::model_store::Seal,
    fabric_engine::model_store::StoredModel,
)> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok((archive, built.seal, stored))
}

#[test]
fn authored_root_pin_is_an_order_constraint_not_declaration_order() {
    let control = fixture(None);
    build_order(&control).unwrap();
    let source = fixture(Some("set_property RT_SIBLING_ORDER 0 [get_cells right]\n"));
    let result = build_order(&source);
    assert!(
        result.is_ok(),
        "root sibling pin must compile: {:#}",
        result.err().unwrap()
    );
}

#[test]
fn selected_unpinned_order_is_admitted_offline_without_repeating_producer_choice() {
    use fabric_engine::term_graph::producer_fact;
    let source = fixture(None);
    let (archive, _seal, stored) = build_order(&source).unwrap();
    fs::remove_dir_all(source.path()).unwrap();
    let context = producer_fact(&stored, "hierarchy_context")
        .unwrap()
        .expect("hierarchy_context fact");
    assert_eq!(
        context["format"],
        fabric_engine::verilog_placement::HIERARCHY_CONTEXT_FORMAT
    );
    assert_eq!(
        fabric_engine::verilog_placement::HIERARCHY_CONTEXT_FORMAT,
        "computwin.native-hierarchy-context.v1"
    );
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        reopened.fabric().unwrap().graph_hierarchy,
        stored.fabric().unwrap().graph_hierarchy
    );
}

#[test]
fn source_free_admission_preserves_pins_and_rejects_order_or_context_mutations() {
    use fabric_engine::{
        model_store::{self, physical},
        term_graph::producer_fact,
    };
    let source = fixture(Some("set_property RT_SIBLING_ORDER 0 [get_cells right]\n"));
    let (archive, seal, stored) = build_order(&source).unwrap();
    fs::remove_dir_all(source.path()).unwrap();
    let context = producer_fact(&stored, "hierarchy_context")
        .unwrap()
        .expect("hierarchy_context fact");
    assert_eq!(
        context["sibling_order"]["right"]["provenance"]["kind"],
        "authored"
    );
    assert_eq!(
        context["sibling_order"]["left"]["provenance"]["kind"],
        "selected"
    );
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let restored = physical::load_primary(&db).unwrap();
    let fabric = restored.fabric().unwrap();
    let nodes = fabric
        .graph_hierarchy
        .iter()
        .map(|n| (n.path.as_str(), (n.sibling_order, n.traversal_order)))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        nodes,
        std::collections::BTreeMap::from([("right", (0, 0)), ("left", (1, 1))])
    );
    let sqlite_path = archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(physical::open_sealed(&sqlite_path, &seal).is_err());
}

#[test]
fn pins_reject_wrong_domains_and_targets_with_exact_diagnostics() {
    for script in [
        "set_property RT_SIBLING_ORDER 0 [get_cells left]\nset_property RT_SIBLING_ORDER 0 [get_cells right]",
        "set_property RT_SIBLING_ORDER 2 [get_cells right]",
        "set_property RT_SIBLING_ORDER -1 [get_cells right]",
        "set_property RT_SIBLING_ORDER 0.5 [get_cells right]",
        "set_property RT_SIBLING_ORDER 0 [get_cells cable]",
        "set_property RT_SIBLING_ORDER 0 [get_cells left]\nset_property RT_SIBLING_ORDER 1 [get_cells left]",
    ] {
        let source = fixture(Some(script));
        let error = build_order(&source).err().expect("invalid RT_SIBLING_ORDER must reject");
        assert!(format!("{error:#}").contains("RT_SIBLING_ORDER"), "{error:#}");
    }
}

#[test]
fn declaration_permutation_preserves_selection_and_wrapper_parent_groups() {
    for script in [
        None,
        Some("set_property RT_SIBLING_ORDER 0 [get_cells right]\n"),
    ] {
        let source = fixture(script);
        let (_, _, first) = build_order(&source).unwrap();
        let file = source.path().join("design.v");
        let original = fs::read_to_string(&file).unwrap();
        let swapped = original.replace(
            "    server left(.uplink(left_end));\n    server right(.uplink(right_end));",
            "    server right(.uplink(right_end));\n    server left(.uplink(left_end));",
        );
        assert_ne!(original, swapped);
        fs::write(&file, swapped).unwrap();
        let (_, _, second) = build_order(&source).unwrap();
        assert_eq!(
            first.fabric().unwrap().graph_hierarchy,
            second.fabric().unwrap().graph_hierarchy
        );
    }
    for modeled in [false, true] {
        let script = if modeled {
            "set_property RT_SIBLING_ORDER 0 [get_cells group]\nset_property RT_SIBLING_ORDER 0 [get_cells group/right]\n"
        } else {
            "set_property RT_SIBLING_ORDER 0 [get_cells group/right]\n"
        };
        let source = fixture(Some(script));
        let file = source.path().join("design.v");
        let original = fs::read_to_string(&file).unwrap();
        let prefix = if modeled {
            "(* rt_spec = \"example.wrapper.v1\" *)\n"
        } else {
            ""
        };
        fs::write(
            &file,
            original.replace("module design;", &format!("{prefix}module wrapper;"))
                + "\nmodule design; wrapper group(); endmodule\n",
        )
        .unwrap();
        if modeled {
            let file = source.path().join("devices.json");
            let mut value: serde_json::Value =
                serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            let mut rack = value["components"][0].clone();
            rack["id"] = "example.wrapper.v1".into();
            rack["kind"] = "rack".into();
            rack["interfaces"] = serde_json::json!({});
            rack["terminals"] = serde_json::json!([]);
            rack["modes"] = serde_json::json!([]);
            rack["facts"] =
                serde_json::json!({"rack_units":{"value":{"literal":42},"unit":"rack_units"}});
            value["components"].as_array_mut().unwrap().push(rack);
            fs::write(file, serde_json::to_vec(&value).unwrap()).unwrap();
        }
        let (_, _, compiled) = build_order(&source).unwrap();
        let fabric = compiled.fabric().unwrap();
        let right = fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == "group/right")
            .unwrap();
        assert_eq!(right.parent_path.as_deref(), modeled.then_some("group"));
        assert_eq!(right.sibling_order, 0);
        assert_eq!(right.traversal_order, u32::from(modeled));
    }
}
