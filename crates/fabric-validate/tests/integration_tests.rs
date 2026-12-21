#![allow(deprecated)]
//! Full-pipeline integration tests for fabric-validate.
//!
//! Each test takes a real native Verilog design project, runs the pipeline
//! (compile design -> lower fabric -> build graph -> family-default graph
//! checks), and verifies the validation report.

use std::path::Path;
use std::sync::Once;

use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use fabric_model::FabricDef;
use fabric_validate::{validate_all, CheckSeverity, GraphContext, ValidationReport};
use tempfile::TempDir;

static SET_CWD: Once = Once::new();

fn ensure_workspace_root() {
    SET_CWD.call_once(|| {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let workspace_root = Path::new(manifest_dir).parent().unwrap().parent().unwrap();
        std::env::set_current_dir(workspace_root).unwrap();
    });
}

/// Native designs exercised by the cross-topology tests.
const DESIGNS: [&str; 3] = [
    "examples/designs/clos/design.v",
    "examples/designs/fat-tree-k4/design.v",
    "examples/designs/dragonfly/design.v",
];

/// Run the graph validation pipeline on a native design project.
fn full_validate(design_path: &str) -> ValidationReport {
    ensure_workspace_root();

    let archive = TempDir::new().expect("Failed to create temp dir");
    fabric_engine::model_store::physical::build_archive(
        Path::new(design_path),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|e| panic!("Failed to compile {design_path}: {e:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path())
        .expect("Failed to open archive");
    let fabric: FabricDef = fabric_engine::model_store::physical::load_primary(&db)
        .expect("Failed to load primary model")
        .fabric()
        .expect("Failed to expand FabricDef");
    let reachability_scope = fabric_engine::native_reachability_scope_contract(&fabric)
        .expect("Failed to derive reachability scope contract");

    let dir = TempDir::new().expect("Failed to create temp dir");
    let graph_path = dir.path().join("test.graph");

    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric)
        .expect("Failed to compute exact GraphIR cardinality");
    let meta = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };

    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(&graph_path, meta, cardinality.num_cables)
            .expect("Failed to create graph builder");
    fabric_engine::lower_fabric_to_graph(&fabric, reachability_scope, &mut builder)
        .expect("Failed to stream typed graph to builder");
    builder.finish().expect("Failed to finish graph build");

    let graph = FabricGraph::open(&graph_path).expect("Failed to open graph");

    // Native designs run the one production graph suite.
    let graph_checks = fabric_validate::graph::production_graph_checks();
    let graph_ctx = GraphContext { graph: &graph };

    validate_all(&graph_checks, Some(&graph_ctx))
}

/// Collect error-severity failures from a report for diagnostic output.
fn error_failures(report: &ValidationReport) -> Vec<String> {
    report
        .checks()
        .iter()
        .filter(|c| !c.passed && c.severity == CheckSeverity::Error)
        .map(|c| format!("{}: {}", c.check_name(), c.message))
        .collect()
}

/// Collect warning-severity failures from a report for diagnostic output.
fn warning_failures(report: &ValidationReport) -> Vec<String> {
    report
        .checks()
        .iter()
        .filter(|c| !c.passed && c.severity == CheckSeverity::Warning)
        .map(|c| format!("{}: {}", c.check_name(), c.message))
        .collect()
}

// ============================================================================
// Native designs validate
// ============================================================================

#[test]
fn test_native_designs_validate() {
    for path in DESIGNS {
        let report = full_validate(path);
        assert!(
            report.passed(),
            "{path} should pass all error-level checks.\nErrors: {:?}",
            error_failures(&report),
        );
        assert!(
            report.summary().total >= 5,
            "{path}: expected at least 5 graph checks, got {}",
            report.summary().total,
        );
        let warnings = warning_failures(&report);
        if !warnings.is_empty() {
            eprintln!("{path} warnings ({}): {:?}", warnings.len(), warnings);
        }
    }
}

// ============================================================================
// Cross-topology consistency checks
// ============================================================================

#[test]
fn test_all_topologies_produce_graph_checks() {
    // Verify that every topology produces the core graph checks.
    let required_graph_checks = [
        "graph.full_mesh_reachability",
        "graph.no_partitions",
        "graph.no_bridges",
        "graph.uniform_degree",
    ];

    for path in &DESIGNS {
        let report = full_validate(path);
        let graph_check_names: Vec<&str> = report
            .checks()
            .iter()
            .filter(|c| c.stage() == fabric_validate::PipelineStage::Graph)
            .map(|c| c.check_name())
            .collect();

        for &required in &required_graph_checks {
            assert!(
                graph_check_names.contains(&required),
                "{}: missing {} check.\nFound: {:?}",
                path,
                required,
                graph_check_names,
            );
        }
        assert!(
            !graph_check_names.contains(&"graph.path_length_bound"),
            "{}: no production suite runs a path-length bound check",
            path,
        );
        for unavailable in ["graph.oversubscription_match", "graph.non_blocking"] {
            assert!(
                !graph_check_names.contains(&unavailable),
                "{path}: default GraphIR suite must omit unavailable lane check {unavailable}",
            );
        }
    }
}

#[test]
fn test_report_summary_consistency() {
    // Verify report summary fields are consistent with check details.
    let report = full_validate("examples/designs/clos/design.v");

    let exact_count = |count: usize| u64::try_from(count).unwrap();
    let total = exact_count(report.checks().len());
    let passed_count = exact_count(report.checks().iter().filter(|c| c.passed).count());
    let error_count = exact_count(
        report
            .checks()
            .iter()
            .filter(|c| !c.passed && c.severity == CheckSeverity::Error)
            .count(),
    );
    let warning_count = exact_count(
        report
            .checks()
            .iter()
            .filter(|c| !c.passed && c.severity == CheckSeverity::Warning)
            .count(),
    );

    assert_eq!(report.summary().total, total, "summary.total mismatch");
    assert_eq!(
        report.summary().passed,
        passed_count,
        "summary.passed mismatch"
    );
    assert_eq!(
        report.summary().failed_errors,
        error_count,
        "summary.failed_errors mismatch"
    );
    assert_eq!(
        report.summary().failed_warnings,
        warning_count,
        "summary.failed_warnings mismatch"
    );

    // `report.passed` should be true iff no error-severity failures
    assert_eq!(
        report.passed(),
        error_count == 0,
        "report.passed should match zero error-severity failures"
    );
}
