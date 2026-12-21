use fabric_engine::{
    build::{self, expand::expand_stored, BuildCx},
    model_store,
    scoped_records::ScopedRecords,
};
use fabric_model::GraphHierarchyNodeDef;
use fabric_verilog::{elaborate::Elaborator, project::Project};
use serde_json::json;
use std::{fs, path::Path, process::Command, sync::Arc};

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command.env_remove("RUST_LOG");
    command
}

fn repeated_racks(project: &Path, script: &str) {
    fs::create_dir(project).unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::copy(
        repo.join("libraries/devices/fabric.v"),
        project.join("devices.v"),
    )
    .unwrap();
    fs::copy(
        repo.join("specifications/illustrative.json"),
        project.join("devices.json"),
    )
    .unwrap();
    fs::write(
        project.join("design.v"),
        r#"
(* rt_spec="illustrative.rack42.v1" *)
module repeated_rack(inout wire up);
    wire [15:0] ports;
    wire a, b;
    assign ports[2] = up;
    rt_leaf16 leaf(.p(ports));
    rt_server left(.uplink(a));
    rt_server right(.uplink(b));
    rt_fiber #(.LENGTH_MM(2000)) cable_a(.a(a), .b(ports[0]));
    rt_fiber #(.LENGTH_MM(3000)) cable_b(.a(b), .b(ports[1]));
endmodule
module design;
    wire a, b;
    repeated_rack first(.up(a));
    repeated_rack second(.up(b));
    rt_fiber #(.LENGTH_MM(1000)) across(.a(a), .b(b));
endmodule
"#,
    )
    .unwrap();
    let manifest = json!({
        "format": "computwin.design.v1",
        "top": "design",
        "sources": ["design.v", "devices.v"],
        "specifications": ["devices.json"],
        "constraints": ["constraints.tcl"],
    });

    fs::write(project.join("design.json"), manifest.to_string()).unwrap();
    fs::write(project.join("constraints.tcl"), script).unwrap();
}

fn oracle(project: &Path) -> Vec<GraphHierarchyNodeDef> {
    let (_archive, _seal, stored) =
        crate::common::build_physical_archive(&project.join("design.v"));
    stored.fabric().unwrap().graph_hierarchy
}

fn wrap_rack_contents(project: &Path) {
    let path = project.join("design.v");
    let rack = "(* rt_spec=\"illustrative.rack42.v1\" *)\nmodule repeated_rack(inout wire up);";
    let source = fs::read_to_string(&path)
        .unwrap()
        .replace(rack, "module rack_contents(inout wire up);")
        .replace(
            "module design;",
            &format!("{rack}\n    rack_contents contents(.up(up));\nendmodule\nmodule design;"),
        );
    fs::write(path, source).unwrap();
}

fn compare_source_units(project: &Path, expected: &[GraphHierarchyNodeDef]) {
    let project = Project::load(&project.join("design.v")).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = Elaborator::default()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    let constraints = build::scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&constraints);
    let model = build::term_lower(&cx).unwrap();
    let units = build::unit::Units::new(&cx, &model).unwrap();
    let rack = cx
        .ids()
        .keys()
        .find(|&term| cx.ids().name(term) == "repeated_rack")
        .unwrap();
    for parent in ["first", "second"] {
        let unit = units.at(rack, parent).unwrap();
        let ranked = |rows: &[GraphHierarchyNodeDef]| {
            rows.iter()
                .map(|node| (node.path.clone(), node.sibling_order))
                .collect::<Vec<_>>()
        };
        let selected = expected
            .iter()
            .filter(|node| node.path == parent || node.parent_path.as_deref() == Some(parent))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(ranked(&unit.fabric.graph_hierarchy), ranked(&selected));
    }
}

fn publish(project: &Path, path: &Path) -> model_store::Seal {
    let output = cli()
        .arg("build")
        .arg(project.join("design.v"))
        .arg("-o")
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    model_store::Seal::from_json(&fs::read(path.join(model_store::SEAL_FILE)).unwrap()).unwrap()
}

#[test]
fn authored_hierarchy_ranks_match_the_flat_model_for_repeated_nonroot_groups() {
    let root_pin = "set_property RT_SIBLING_ORDER 0 [get_cells first/right]\n\
                    set_property RT_SIBLING_ORDER 0 [get_cells second]\n";
    let scoped_pin = "current_block repeated_rack {\n\
                      set_property RT_SIBLING_ORDER 0 [get_cells right]\n\
                      }\n\
                      set_property RT_SIBLING_ORDER 2 [get_cells first/leaf]\n";
    let transparent_pin = "current_block rack_contents {\n\
                           set_property RT_SIBLING_ORDER 0 [get_cells right]\n\
                           }\n\
                           set_property RT_SIBLING_ORDER 2 [get_cells first/contents/leaf]\n";
    for (script, transparent, groups) in [
        (
            root_pin,
            false,
            [
                ("second", ["leaf", "left", "right"]),
                ("first", ["right", "leaf", "left"]),
            ],
        ),
        (
            scoped_pin,
            false,
            [
                ("first", ["right", "left", "leaf"]),
                ("second", ["right", "leaf", "left"]),
            ],
        ),
        (
            transparent_pin,
            true,
            [
                (
                    "first",
                    ["contents/right", "contents/left", "contents/leaf"],
                ),
                (
                    "second",
                    ["contents/right", "contents/leaf", "contents/left"],
                ),
            ],
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("source");
        repeated_racks(&project, script);
        if transparent {
            wrap_rack_contents(&project);
        }
        let expected = oracle(&project);
        assert_eq!(
            expected
                .iter()
                .map(|node| node.path.clone())
                .collect::<Vec<_>>(),
            groups
                .into_iter()
                .flat_map(|(parent, children)| {
                    std::iter::once(parent.to_owned())
                        .chain(children.map(|name| format!("{parent}/{name}")))
                })
                .collect::<Vec<_>>()
        );
        compare_source_units(&project, &expected);
        let artifact = tmp.path().join("ordinary.graph");
        let seal = publish(&project, &artifact);
        assert!(seal.graph.is_none());
        fs::remove_dir_all(&project).unwrap();
        let stored =
            model_store::read_sealed(&artifact.join(model_store::MODEL_FILE), &seal).unwrap();
        let fabric = stored.fabric().unwrap();
        let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
        let (graph, _index) =
            fabric_verify::generators::build_graph_from_def_with_scope(&fabric, scope).unwrap();
        let mut ranked = graph
            .hierarchy_nodes()
            .unwrap()
            .map(|node| {
                (
                    node.label().to_owned(),
                    node.parent().map(|parent| parent.label().to_owned()),
                    node.sibling_order(),
                    node.traversal_order(),
                )
            })
            .collect::<Vec<_>>();
        ranked.sort_by_key(|entry| entry.3);
        assert_eq!(
            ranked,
            expected
                .iter()
                .map(|node| {
                    (
                        node.path.clone(),
                        node.parent_path.clone(),
                        node.sibling_order,
                        node.traversal_order,
                    )
                })
                .collect::<Vec<_>>()
        );

        repeated_racks(&project, script);
        if transparent {
            wrap_rack_contents(&project);
        }
        let artifact = tmp.path().join("bounded.graph");
        let seal = publish(&project, &artifact);
        assert!(seal.graph.is_none());
        fs::remove_dir_all(&project).unwrap();
        let stored =
            model_store::read_sealed(&artifact.join(model_store::MODEL_FILE), &seal).unwrap();
        assert_eq!(expand_stored(&stored).unwrap().graph_hierarchy, expected);
        let records = ScopedRecords::new(Arc::new(stored)).unwrap();
        for parent in ["first", "second"] {
            let placement = records.placement(parent).unwrap();
            let observed = records.fabric(&placement).unwrap().graph_hierarchy;
            let members = |rows: &[GraphHierarchyNodeDef]| {
                rows.iter()
                    .filter(|node| node.parent_path.as_deref() == Some(parent))
                    .map(|node| (node.path.clone(), node.sibling_order))
                    .collect::<Vec<_>>()
            };
            assert_eq!(members(&observed), members(&expected));
        }
    }
}

#[test]
fn conflicting_source_and_resealed_hierarchy_pins_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("source");
    let valid = "set_property RT_SIBLING_ORDER 0 [get_cells first/right]\n\
                 set_property RT_SIBLING_ORDER 2 [get_cells first/leaf]\n";
    repeated_racks(&project, valid);
    fs::write(
        project.join("constraints.tcl"),
        valid.replace("ORDER 2", "ORDER 0"),
    )
    .unwrap();
    let artifact = tmp.path().join("broken.graph");
    let rejected = cli()
        .arg("build")
        .arg(project.join("design.v"))
        .arg("-o")
        .arg(&artifact)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        error.contains("constraints.tcl:1: RT_SIBLING_ORDER on first/right"),
        "{error}"
    );
    assert!(
        error.contains("RT_SIBLING_ORDER duplicate pin under the same parent"),
        "{error}"
    );

    fs::write(project.join("constraints.tcl"), valid).unwrap();
    let artifact = tmp.path().join("valid.graph");
    let seal = publish(&project, &artifact);
    fs::remove_dir_all(&project).unwrap();
    let mut stored =
        model_store::read_sealed(&artifact.join(model_store::MODEL_FILE), &seal).unwrap();
    let pins = stored
        .model
        .root_facts
        .get_mut("authored_hierarchy_pins")
        .unwrap();
    let leaf = pins
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|pin| pin["target"] == "leaf")
        .unwrap();
    leaf["slot"] = json!(0);
    let damaged = tmp.path().join("damaged.sqlite");
    fs::copy(artifact.join(model_store::MODEL_FILE), &damaged).unwrap();
    let db = rusqlite::Connection::open(&damaged).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE design_fact SET value=? WHERE name='authored_hierarchy_pins'",
            [pins.to_string()]
        )
        .unwrap(),
        1
    );
    drop(db);
    let resealed = model_store::physical::seal(&damaged).unwrap();
    assert_ne!(resealed.model_id, seal.model_id);
    let opened = model_store::read_sealed(&damaged, &resealed).unwrap();
    let error = expand_stored(&opened).unwrap_err();
    assert!(format!("{error:#}").contains("saved RT_SIBLING_ORDER duplicate pin"));
    let records = ScopedRecords::new(Arc::new(opened)).unwrap();
    let placement = records.placement("first").unwrap();
    assert!(format!("{:#}", records.fabric(&placement).unwrap_err())
        .contains("saved RT_SIBLING_ORDER duplicate pin"));
}
