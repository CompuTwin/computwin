//! RT-ARCH-105 schema 2 multi-segment legs through the public CLI: a harness
//! whose branches hand over at panel faces builds to a graph in which cutting
//! the assembly fails each of its four legs exactly once, and cutting one
//! binary remainder fails exactly the one composed leg it carries.
//!
//! Fixture: RT-ARCH-188's `LEG_ON_PANEL` design over the configured
//! designer-shuffle parts (no vendor identity claimed); the literal route
//! oracle lives in `crates/fabric-engine/tests/verilog_panel_harness.rs`.
use std::{
    fs,
    process::{Command, Output},
};

#[path = "../../fabric-engine/tests/support/designer_panel.rs"]
mod designer_panel;
use designer_panel::{designer_project, LEG_ON_PANEL};

fn ok(output: Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn cutting_a_panel_composed_harness_fails_each_leg_once() {
    let project = designer_project(LEG_ON_PANEL);
    let graph_dir = project.path().join("legs.graph");
    ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(
            project
                .path()
                .join("examples/designs/designer-shuffle/design.v"),
        )
        .arg("-o")
        .arg(&graph_dir)
        .output()
        .unwrap());
    let (seal, saved) = crate::common::verified_model(&graph_dir);
    assert!(seal.graph.is_none());
    let design = project
        .path()
        .join("examples/designs/designer-shuffle/design.v");
    crate::common::assert_source_anchor_rebuilds(&design, &seal);
    let saved_fabric = saved.fabric().unwrap();
    let (graph, _index) = crate::common::flat_graph(&saved_fabric);
    let producer = saved.disclosures().unwrap();
    let (report, graph) = fabric_verify::design_validation::with_design_validation(
        fabric_verify::design_validation::DesignCheckInputs {
            fabric: &saved_fabric,
            producer: &producer,
        },
        graph,
        Default::default(),
        |report| report.into_display_report(),
    )
    .unwrap();
    assert_eq!(
        saved.checks,
        serde_json::to_value(report.checks())
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    );
    let (model_graph, _model_index) = crate::common::graph_of_saved_model(&graph_dir);

    let bounded = project.path().join("bounded.graph");
    ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&bounded)
        .output()
        .unwrap());
    let (bounded_seal, bounded_model) = crate::common::verified_model(&bounded);
    assert!(bounded_seal.graph.is_none());

    assert_eq!(saved.checks, bounded_model.checks);
    for name in graph.cable_names() {
        assert_eq!(
            graph.fail_cable_by_name(&name).unwrap().edges,
            model_graph.fail_cable_by_name(&name).unwrap().edges,
            "{name}"
        );
    }
    let edges = |cable: &str| graph.fail_cable_by_name(cable).unwrap().edges;
    let harness = edges("rack/harness");
    let patches: Vec<_> = (0..3)
        .map(|pair| edges(&format!("rack/pairs[{pair}]/patch")))
        .collect();
    let leaf_patch = edges("rack/leaf_patch");
    // One composed leg per patch: each patch cut is a nonempty subset of the
    // harness cut, the patch cuts are disjoint, and the harness cut is exactly
    // those three legs plus its direct server leg, each counted once.
    let per_leg = patches[0].len();
    assert!(per_leg > 0);
    for (index, patch) in patches.iter().enumerate() {
        assert_eq!(patch.len(), per_leg, "patch {index}");
        assert!(patch.is_subset(&harness), "patch {index}");
        for other in &patches[index + 1..] {
            assert!(patch.is_disjoint(other));
        }
    }
    assert_eq!(harness.len(), 4 * per_leg);
    assert!(harness.is_disjoint(&leaf_patch));
}

#[test]
fn validate_replays_the_saved_declared_panel_domains() {
    use designer_panel::{declared_panel_hdl, DOMAIN_AND_PLANES, PLANE_ELEMENTS};
    use fabric_engine::model_store::{self, MODEL_FILE, SEAL_FILE};

    let project = designer_project(&declared_panel_hdl(2, false));
    let design = project.path().join("examples/designs/designer-shuffle");
    let manifest = design.join("design.json");
    let mut input: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();

    input["constraints"] = serde_json::json!(["constraints-isolation.tcl"]);
    fs::write(&manifest, input.to_string()).unwrap();
    fs::write(
        design.join("constraints-isolation.tcl"),
        format!(
            "{DOMAIN_AND_PLANES}\ncurrent_block shuffle_rack {{{}}}\n",
            PLANE_ELEMENTS.replace("PREFIX", "")
        ),
    )
    .unwrap();
    let output = tempfile::tempdir().unwrap();
    let graph = output.path().join("panel.graph");
    let cli = env!("CARGO_BIN_EXE_computwin");
    ok(Command::new(cli)
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    project.close().unwrap();
    let validate = || {
        Command::new(cli)
            .arg("validate")
            .arg(&graph)
            .output()
            .unwrap()
    };
    let result = validate();
    let text = String::from_utf8(result.stdout.clone()).unwrap();
    ok(result);
    assert!(text.contains("graph.fabric_only_reachability") && text.contains("racks%5B10%5D"));
    assert!(text.contains("evidence_level=diagnostic_only"));
    assert!(!text.contains("validate.rederivation"), "{text}");

    let (seal, mut saved) = crate::common::verified_model(&graph);
    let bridge = saved
        .checks
        .iter_mut()
        .find(|row| row["check_name"] == "graph.no_bridges")
        .unwrap();
    let shared = bridge["details"]["shared_risk_segments"].as_u64().unwrap();
    assert_eq!(shared, 2);
    bridge["details"]["shared_risk_segments"] = (shared + 1).into();
    let original = bridge["message"].as_str().unwrap().to_owned();
    let wrong = original.replace("2 physical segment", "3 physical segment");
    assert_ne!(original, wrong);
    bridge["message"] = wrong.into();
    let database = graph.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&database).unwrap();
    assert_eq!(db.execute(
        "UPDATE validation SET result=?1 WHERE json_extract(result, '$.check_name')='graph.no_bridges'",
        [bridge.to_string()],
    ).unwrap(), 1);
    drop(db);
    let changed = model_store::physical::seal(&database).unwrap();
    assert_ne!(changed.model_id, seal.model_id);
    fs::write(graph.join(SEAL_FILE), changed.to_json().unwrap()).unwrap();
    let result = validate();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("graph.no_bridges"));
}
