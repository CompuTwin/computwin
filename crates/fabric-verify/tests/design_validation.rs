//! Shared native design validation over compiled Verilog designs.

use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use fabric_model::disclosures::ProducerDisclosures;
use fabric_model::FabricDef;
use fabric_verify::design_validation::{
    with_design_validation, DesignCheckInputs, DesignValidationOptions,
};
use std::path::Path;

const DESIGN: &str = "examples/designs/fat-tree-k4/design.v";

fn native() -> FabricDef {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &root.join(DESIGN),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("failed to compile {DESIGN}: {error:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

fn lower(fabric: &FabricDef) -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("validation.graph");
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

static NO_PRODUCER: std::sync::LazyLock<ProducerDisclosures> =
    std::sync::LazyLock::new(ProducerDisclosures::default);

fn inputs(fabric: &FabricDef) -> DesignCheckInputs<'_> {
    DesignCheckInputs {
        fabric,
        producer: &NO_PRODUCER,
    }
}

#[test]
fn shared_pipeline_produces_a_diagnostic_report() {
    let fabric = native();
    let (_directory, graph) = lower(&fabric);
    let (summary, _graph) = with_design_validation(
        inputs(&fabric),
        graph,
        DesignValidationOptions::default(),
        |report| Ok(*report.summary()),
    )
    .expect("shared pipeline must run all native checks against retained evidence");
    assert!(summary.total > 0);
}

#[test]
fn every_native_occurrence_is_pageable_with_exact_totals() {
    let fabric = native();
    let (_directory, graph) = lower(&fabric);
    with_design_validation(
        inputs(&fabric),
        graph,
        DesignValidationOptions::default(),
        |mut report| {
            let summary = *report.summary();
            assert!(report
                .page(None, 0)
                .unwrap_err()
                .to_string()
                .contains("positive"));
            let first = report.page(None, 1)?;
            let saved = first.next.clone().unwrap();
            let replay = report.page(Some(saved.clone()), 3)?;
            let again = report.page(Some(saved), 3)?;
            assert_eq!(
                serde_json::to_value(
                    replay
                        .items
                        .iter()
                        .map(|r| (r.sequence, &r.check))
                        .collect::<Vec<_>>()
                )
                .unwrap(),
                serde_json::to_value(
                    again
                        .items
                        .iter()
                        .map(|r| (r.sequence, &r.check))
                        .collect::<Vec<_>>()
                )
                .unwrap(),
            );
            let mut page = first;
            let mut count = 0u64;
            let mut classified = [0u64; 4];
            loop {
                assert!(page.items.len() <= 3);
                for row in page.items {
                    assert_eq!(row.sequence, count);
                    count += 1;
                    let bucket = if row.check.passed {
                        0
                    } else {
                        match row.check.severity {
                            fabric_validate::CheckSeverity::Error => 1,
                            fabric_validate::CheckSeverity::Warning => 2,
                            fabric_validate::CheckSeverity::Info => 3,
                        }
                    };
                    classified[bucket] += 1;
                }
                assert_eq!(*report.summary(), summary);
                let Some(next) = page.next else { break };
                page = report.page(Some(next), 3)?;
            }
            assert_eq!(count, summary.total);
            assert_eq!(
                classified,
                [
                    summary.passed,
                    summary.failed_errors,
                    summary.failed_warnings,
                    summary.failed_informational
                ]
            );
            let displayed = report.into_display_report()?;
            assert_eq!(*displayed.summary(), summary);
            assert_eq!(displayed.checks().len() as u64, summary.total);
            assert!(displayed
                .checks()
                .iter()
                .any(|c| c.check_name().starts_with("graph.")));
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn cursor_cannot_cross_report_lifetimes() {
    let fabric = native();
    let (_first_directory, graph) = lower(&fabric);
    let (cursor, _) = with_design_validation(
        inputs(&fabric),
        graph,
        DesignValidationOptions::default(),
        |mut report| Ok(report.page(None, 1)?.next.unwrap()),
    )
    .unwrap();
    let (_second_directory, graph) = lower(&fabric);
    with_design_validation(
        inputs(&fabric),
        graph,
        DesignValidationOptions::default(),
        |mut report| {
            assert!(report
                .page(Some(cursor), 1)
                .unwrap_err()
                .to_string()
                .contains("different native report"));
            assert_eq!(report.page(None, 1)?.items[0].sequence, 0);
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn consumer_failure_is_returned_without_a_successful_result() {
    let fabric = native();
    let (_directory, graph) = lower(&fabric);
    let error = with_design_validation(
        inputs(&fabric),
        graph,
        DesignValidationOptions::default(),
        |_report| -> anyhow::Result<()> { anyhow::bail!("consumer-stopped") },
    )
    .err()
    .unwrap();
    assert_eq!(error.to_string(), "consumer-stopped");
}

#[test]
fn explicit_resilience_selection_reaches_the_shared_pipeline() {
    let fabric = native();
    for enabled in [false, true] {
        let (_directory, graph) = lower(&fabric);
        let (report, _graph) = with_design_validation(
            inputs(&fabric),
            graph,
            DesignValidationOptions {
                fabric_only_n_minus_1: enabled,
                ..Default::default()
            },
            |report| report.into_display_report(),
        )
        .unwrap();
        assert_eq!(
            report
                .checks()
                .iter()
                .any(|c| c.check_name() == "graph.fabric_only_n_minus_1_resilience"),
            enabled
        );
    }
}

/// RT-ARCH-772: every graph check name the registry advertises is one the
/// production pipeline runs, so a `--checks` filter or `--deny-warning` on a
/// registered name can never select a check that never executes.
#[test]
fn every_registered_graph_check_runs_in_production() {
    let fabric = native();
    let (_directory, graph) = lower(&fabric);
    let (report, _graph) = with_design_validation(
        inputs(&fabric),
        graph,
        DesignValidationOptions::default(),
        |report| report.into_display_report(),
    )
    .unwrap();
    let mut emitted = std::collections::BTreeMap::<String, usize>::new();
    for check in report.checks() {
        if check.check_name().starts_with("graph.") {
            *emitted.entry(check.check_name().to_string()).or_default() += 1;
        }
    }
    let registered = fabric_validate::production_check_descriptors()
        .map(|descriptor| descriptor.name().to_string())
        .filter(|name| name != fabric_validate::PREPARED_TIER_FACTS_CHECK.name())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        emitted
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        registered,
        "registered graph checks and the checks production runs differ"
    );
    assert!(emitted.values().all(|&count| count == 1), "{emitted:?}");
}

/// RT-ARCH-766 F12: MK1-MK4 walk mate groups in key order, so the same input
/// names the same first offender on every run (it was a fresh `HashMap`
/// walk per call).
#[test]
fn mk_first_offender_is_stable_and_in_key_order() {
    use fabric_model::connector_id::ConnectorId;
    let catalog = fabric_model::breakout::CheckedConnectorCatalog::select_builtin()
        .unwrap()
        .into_profiles();
    let fabric = |ends: usize| {
        let mut fabric = FabricDef::new("mate-groups");
        // Insert in reverse so connector order is not key order.
        for group in (0..8).rev() {
            for end in 0..ends {
                fabric.connectors.push(fabric_model::ConnectorDef {
                    authored_cable_id: None,
                    id: ConnectorId::Opaque(format!("k{group}/end{end}").into()),
                    connector_type: "Bogus".into(),
                    bind_port: Some(format!("dev{group}/p{end}")),
                    parent: None,
                    parent_index: None,
                    position: None,
                    mate_key: Some(format!("k{group}")),
                    bundle_name: None,
                    label: None,
                    label_positions: None,
                    length_m: None,
                    part: None,
                    medium: None,
                });
            }
        }
        fabric
    };
    for (ends, invariant) in [(2, "MK2"), (3, "MK1")] {
        let fabric = fabric(ends);
        for _ in 0..64 {
            let error = fabric_verify::invariants::mate_key_contract_summary(&fabric, &catalog)
                .err()
                .expect("every group is invalid");
            assert!(error.invariant.starts_with(invariant), "{error:?}");
            assert!(error.message.contains("k0"), "{}", error.message);
        }
    }
}

fn budget(scope: &str, used: u64, cap: u64) -> fabric_model::power::PowerBudgetDisclosure {
    fabric_model::power::PowerBudgetDisclosure::assess(
        &fabric_model::power::PowerBudgetAssessment {
            scope: scope.into(),
            basis: fabric_model::power::PowerBasis::Configured,
            members: Vec::new(),
            used_milliwatts: used,
            effective_cap_milliwatts: cap,
            placements: 1,
        },
    )
    .unwrap()
}

fn producer_rows(producer: &ProducerDisclosures) -> Vec<fabric_validate::CheckResult> {
    let fabric = native();
    let (_directory, graph) = lower(&fabric);
    let (report, _graph) = with_design_validation(
        DesignCheckInputs {
            fabric: &fabric,
            producer,
        },
        graph,
        DesignValidationOptions::default(),
        |report| report.into_display_report(),
    )
    .unwrap();
    report
        .checks()
        .iter()
        .filter(|check| {
            matches!(
                check.check_name(),
                "verify.IsolationIndependence" | "verify.PowerBudgetNearCap"
            )
        })
        .cloned()
        .collect()
}

/// RT-ARCH-765: accepted isolation findings and near-cap budgets are failed
/// warning rows with bounded details; declared groups and budgets without
/// either pass visibly; a design with neither has no row.
#[test]
fn producer_disclosures_become_bounded_warning_rows() {
    use fabric_model::isolation::{IsolationFinding, IsolationFindingKind, IsolationSeverity};
    use fabric_validate::CheckSeverity;
    assert!(producer_rows(&ProducerDisclosures::default()).is_empty());

    let near = budget("hot", 2_200, 2_400);
    let producer = ProducerDisclosures {
        isolation_contracts: vec!["g".into()],
        isolation_findings: vec![
            {
                let mut finding = IsolationFinding::new(
                    "g",
                    IsolationSeverity::Warning,
                    IsolationFindingKind::SharedElement,
                    vec!["a".into(), "b".into()],
                    "m".into(),
                );
                finding.element = Some("s0".into());
                finding.element_kind = Some("switch".into());
                finding.via = vec!["s0/p0 - t0/p0".into()];
                finding
            },
            {
                let mut finding = IsolationFinding::new(
                    "g",
                    IsolationSeverity::Warning,
                    IsolationFindingKind::CrossingLink,
                    vec!["a".into(), "b".into()],
                    "n".into(),
                );
                finding.link = Some("s1/p0 - t1/p0".into());
                finding.ports = vec!["s1/p0".into(), "t1/p0".into()];
                finding.assembly = vec!["c1".into()];
                finding
            },
        ],
        power_budgets: vec![near.clone(), budget("cool", 50, 100)],
        ..Default::default()
    };
    let rows = producer_rows(&producer);
    let isolation = rows
        .iter()
        .filter(|row| row.check_name() == "verify.IsolationIndependence")
        .collect::<Vec<_>>();
    assert_eq!(isolation.len(), 2, "{rows:?}");
    let row = isolation[0];
    assert!(!row.passed);
    assert_eq!(row.severity, CheckSeverity::Warning);
    assert_eq!(row.message, "plane contract g: m");
    let details = row.details.as_ref().unwrap();
    assert_eq!(details["contract"], "g");
    assert_eq!(details["severity"], "warning");
    assert_eq!(details["kind"], "shared_element");
    assert_eq!(details["planes"], serde_json::json!(["a", "b"]));
    assert_eq!(details["element"], "s0");
    assert_eq!(details["element_kind"], "switch");
    assert_eq!(details["via"], serde_json::json!(["s0/p0 - t0/p0"]));
    let details = isolation[1].details.as_ref().unwrap();
    assert_eq!(details["kind"], "crossing_link");
    assert_eq!(details["link"], "s1/p0 - t1/p0");
    assert_eq!(details["ports"], serde_json::json!(["s1/p0", "t1/p0"]));
    assert_eq!(details["assembly"], serde_json::json!(["c1"]));

    let power = rows
        .iter()
        .filter(|row| row.check_name() == "verify.PowerBudgetNearCap")
        .collect::<Vec<_>>();
    assert_eq!(power.len(), 1, "{rows:?}");
    assert!(!power[0].passed);
    assert_eq!(power[0].severity, CheckSeverity::Warning);
    assert_eq!(
        power[0].details.as_ref().unwrap(),
        &serde_json::to_value(&near).unwrap()
    );

    // Declared and clean: one passing row each, so the result is visible.
    let clean = ProducerDisclosures {
        isolation_contracts: vec!["g".into(), "h".into()],
        isolation_findings: Vec::new(),
        power_budgets: vec![budget("cool", 50, 100)],
        ..Default::default()
    };
    let rows = producer_rows(&clean);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|row| row.passed), "{rows:?}");
}
