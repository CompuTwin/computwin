//! RT-ARCH-772 (XIAO dogfooding): a design that places some devices in racks
//! warns about the devices it leaves unplaced. Fully placed and wholly
//! unplaced designs emit no row.

use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use fabric_model::FabricDef;
use fabric_validate::CheckSeverity;
use fabric_verify::design_validation::{
    with_design_validation, DesignCheckInputs, DesignValidationOptions,
};
use std::path::Path;

const CHECK: &str = "verify.RackPlacementCoverage";

fn compile(design: &str) -> FabricDef {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &root.join(design),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("failed to compile {design}: {error:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

fn lower(fabric: &FabricDef) -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("placement.graph");
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &path,
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(&path).unwrap();
    (directory, graph)
}

fn coverage_rows(design: &str) -> Vec<fabric_validate::CheckResult> {
    let fabric = compile(design);
    let (_directory, graph) = lower(&fabric);
    let (report, _graph) = with_design_validation(
        DesignCheckInputs {
            fabric: &fabric,
            producer: &Default::default(),
        },
        graph,
        DesignValidationOptions::default(),
        |report| report.into_display_report(),
    )
    .unwrap();
    report
        .checks()
        .iter()
        .filter(|check| check.check_name() == CHECK)
        .cloned()
        .collect()
}

#[test]
fn partially_placed_design_warns_about_unplaced_devices() {
    let rows = coverage_rows("examples/designs/rack-to-chip/design.v");
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert!(!row.passed);
    assert_eq!(row.severity, CheckSeverity::Warning);
    assert!(
        row.message
            .contains("2 of 12 devices have no rack placement"),
        "{}",
        row.message
    );
    for device in ["spine_a (no rack ancestor)", "spine_b (no rack ancestor)"] {
        assert!(row.message.contains(device), "{}", row.message);
    }
}

#[test]
fn fully_placed_and_unplaced_designs_emit_no_row() {
    for design in [
        "examples/designs/fat-tree-k4/design.v",
        "examples/designs/minimal-leaf-spine/design.v",
    ] {
        assert!(coverage_rows(design).is_empty(), "{design}");
    }
}
