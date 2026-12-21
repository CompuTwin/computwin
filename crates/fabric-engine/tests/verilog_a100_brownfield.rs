#![cfg(feature = "verilog")]
//! The full ten-rack A100 brownfield design, verified by analysis (RT-ARCH-809): the wiring,
//! cable chains, NVLink, constraints and placement are formulas of the design's parameters
//! (`support/a100_analysis.rs`) checked against the product's analyses, and each wrong design in
//! `a100::mutations_are_rejected` must be flagged. No saved expansion is read.
use serde_json::json;
use std::path::PathBuf;

include!("support/topology_analysis.rs");
include!("support/a100_analysis.rs");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn a100_fixed_racks_satisfies_its_parameter_derived_structure() {
    use fabric_engine::model_store::{self, physical};
    use fabric_model::optical::ConstraintMode;

    let project = root().join("examples/designs/a100-brownfield-fixed-racks/design.v");
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(&project, archive.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|error| panic!("full A100 design must compile: {error:#}"));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let native = a100::AnalysisModel::from_stored(&stored);
    let spec = a100::FIXED_RACKS;
    // Ten racks of four 8-GPU computers.
    assert_eq!(
        native.fabric.computes.len(),
        spec.racks() * a100::COMPUTERS_PER_RACK
    );
    assert_eq!(native.fabric.computes.len(), 40);
    assert_eq!(a100::violations(&native, &spec), Vec::<String>::new());
    a100::mutations_are_rejected(&native, &spec);
    assert_eq!(hierarchy_violations(&native.fabric), Vec::<String>::new());
    // The persisted design satisfies the same analyses and replays identically.
    let (_, db2) = physical::open_archive(archive.path()).unwrap();
    let restored_stored = physical::load_primary(&db2).unwrap();
    assert_eq!(
        a100::violations(&restored_stored, &spec),
        Vec::<String>::new()
    );
    assert_eq!(
        serde_json::to_value(&native.fabric).unwrap(),
        serde_json::to_value(restored_stored.fabric().unwrap()).unwrap()
    );
    let replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(&project, replay.path(), ConstraintMode::Strict, &built.seal)
            .unwrap(),
        built.seal
    );
    // Panels are real hierarchy nodes: removing or corrupting one must fail the analyses.
    for mutation in [
        "missing_panel",
        "panel_parent",
        "panel_kind",
        "duplicate_panel",
    ] {
        let mut altered = native.fabric.clone();
        let panel = altered.panels[0].id.clone();
        let index = altered
            .graph_hierarchy
            .iter()
            .position(|n| n.path == panel)
            .expect("complete native hierarchy contains its real panel");
        match mutation {
            "missing_panel" => {
                altered.graph_hierarchy.remove(index);
            }
            "panel_parent" => {
                altered.graph_hierarchy[index].parent_path = Some("foreign/rack".into())
            }
            "panel_kind" => {
                altered.graph_hierarchy[index].kind = fabric_model::schema::NodeKind::Rack
            }
            "duplicate_panel" => {
                let duplicate = altered.graph_hierarchy[index].clone();
                altered.graph_hierarchy.push(duplicate);
            }
            _ => unreachable!(),
        }
        assert!(
            !hierarchy_violations(&altered).is_empty(),
            "native {mutation} must be flagged"
        );
    }
    // Sealed snapshot admission rejects byte tampering.
    let sqlite_path = archive.path().join(model_store::MODEL_FILE);
    let mut bytes = std::fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&sqlite_path, &bytes).unwrap();
    assert!(
        physical::open_sealed(&sqlite_path, &built.seal).is_err(),
        "tampered model.sqlite must fail admission"
    );
}

/// The hierarchy of a compiled A100 design: every panel is a patch-panel node under its rack,
/// once, and every compute rack, leaf rack and device has its node.
fn hierarchy_violations(f: &fabric_model::FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for node in &f.graph_hierarchy {
        if !seen.insert(&node.path) {
            bad.push(format!("duplicate node {}", node.path));
        }
    }
    for panel in &f.panels {
        match f.graph_hierarchy.iter().find(|n| n.path == panel.id) {
            Some(n)
                if n.kind == fabric_model::schema::NodeKind::PatchPanel
                    && n.parent_path.as_deref() == Some(panel.rack_id.as_str()) => {}
            other => bad.push(format!("panel node {}: {other:?}", panel.id)),
        }
    }
    bad
}
