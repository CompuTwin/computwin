//! Shared native design validation with complete, lazily rendered findings.
//!
//! The same check orchestration serves CLI presentation and snapshot consumers.
//! The scoped callback cannot retain indexes borrowing the owned graph. It can
//! copy bounded pages into a separately owned, accounted result store.
//! Policy mapping, current-input freshness, deadlines and response byte limits
//! belong to the caller; native errors retain their original causes. Validation
//! findings are diagnostic: checked authority is a separate native certificate
//! (`fabric_trust::native_certificate`).

use anyhow::{Context, Result};
use fabric_graph::FabricGraph;
use fabric_model::FabricDef;

/// Retained canonical native input.
pub struct DesignCheckInputs<'a> {
    pub fabric: &'a FabricDef,
    /// What the producer accepted: isolation findings and power budgets.
    pub producer: &'a fabric_model::disclosures::ProducerDisclosures,
}

/// Explicit execution options; authority policy is a separate decision.
#[derive(Default)]
pub struct DesignValidationOptions {
    pub fabric_only_n_minus_1: bool,
    /// The strict per-NIC form of the same check (`graph.fabric_only_n_minus_1_per_nic_resilience`).
    pub fabric_only_n_minus_1_per_nic: bool,
}

pub use fabric_validate::composed_report::{
    adapt_formal_invariant_violation, composed_design_report,
    composed_design_report_with_conductors, composed_design_report_with_violations,
    DesignReportCursor, DesignReportPage, DesignValidationReport, SequencedCheck,
};

/// The vertex paths of the power sources: output terminals of the parts that are not conductors
/// (a feed's `out`). The graph keeps no direction, so the rows that tell a load that lost its
/// source from one that did not read it from the power network.
fn power_source_paths(fabric: &FabricDef) -> Vec<String> {
    let network = &fabric.power_network;
    let mut paths = Vec::new();
    for (reference, terminal) in network.terminals() {
        if terminal.direction != fabric_model::conductors::TerminalDirection::Output
            || network
                .parts
                .get(&reference.part)
                .is_none_or(|part| part.conductor)
        {
            continue;
        }
        paths.push(format!("{}/{}", reference.part, reference.terminal));
        paths.push(format!(
            "{}/{}",
            reference.part,
            fabric_model::identifier_escape::escape(&reference.terminal)
        ));
    }
    paths
}

/// Run the CLI's native check families against retained canonical evidence.
///
/// The graph is built once into one shared component index. The report
/// callback runs while that index is alive and the graph is returned beside the
/// callback's result. Check severity is independent of any certificate; callers
/// apply their authority policy.
pub fn with_design_validation<T>(
    inputs: DesignCheckInputs<'_>,
    graph: FabricGraph,
    options: DesignValidationOptions,
    consume: impl FnOnce(DesignValidationReport) -> Result<T>,
) -> Result<(T, FabricGraph)> {
    with_design_validation_for_terms(inputs, graph, options, None, consume)
}

/// The resilience checks requested in addition to the default design checks, in report order.
pub fn fabric_failure_checks(
    aggregate: bool,
    per_nic: bool,
) -> Vec<Box<dyn fabric_validate::GraphCheck>> {
    let mut checks: Vec<Box<dyn fabric_validate::GraphCheck>> = Vec::new();
    if aggregate {
        checks.push(Box::new(
            fabric_validate::graph::FabricOnlyNMinus1Resilience,
        ));
    }
    if per_nic {
        checks.push(Box::new(
            fabric_validate::graph::FabricOnlyNMinus1PerNicResilience,
        ));
    }
    checks
}

/// Validate every available check when reviewing a term model that recorded unavailable bridge
/// evidence. The saved bridge check stays unavailable even where a flat graph can be materialized.
pub fn with_design_validation_for_terms<T>(
    inputs: DesignCheckInputs<'_>,
    graph: FabricGraph,
    options: DesignValidationOptions,
    bridge_unavailability: Option<&str>,
    consume: impl FnOnce(DesignValidationReport) -> Result<T>,
) -> Result<(T, FabricGraph)> {
    struct UnavailableBridge(String);
    impl fabric_validate::GraphCheck for UnavailableBridge {
        fn descriptor(&self) -> fabric_validate::CheckDescriptor {
            fabric_validate::graph::NoBridges::DESCRIPTOR
        }

        fn check(&self, _: &fabric_validate::GraphContext) -> fabric_validate::CheckResult {
            fabric_validate::graph::word_no_bridges(
                &fabric_analysis::check_summary::BridgeSummary::NotComputed {
                    reason: self.0.clone(),
                },
            )
        }
    }
    let DesignCheckInputs { fabric, producer } = inputs;
    // The checks below share one preparation of the fabric's internal topology (RT-ARCH-760).
    let _topology = fabric.topology_scope();

    // The rows about reachability domains name their members and say whether they were declared.
    let mut graph_checks = fabric_validate::graph::production_graph_checks_for(
        fabric_validate::domains::DomainDescriptors::from_fabric(fabric)
            .with_sources(power_source_paths(fabric))
            .with_accepted_isolation(
                producer
                    .contract_domains
                    .iter()
                    .map(|entry| (entry.contract.clone(), entry.domains.clone())),
            )
            .with_plane_contracts(producer.plane_contracts.iter().cloned()),
    );
    if let Some(reason) = bridge_unavailability {
        let bridge = graph_checks
            .iter_mut()
            .find(|check| check.descriptor() == fabric_validate::graph::NoBridges::DESCRIPTOR)
            .context("the design validation suite has no bridge check")?;
        *bridge = Box::new(UnavailableBridge(reason.to_owned()));
    }
    graph_checks.extend(fabric_failure_checks(
        options.fabric_only_n_minus_1,
        options.fabric_only_n_minus_1_per_nic,
    ));
    let components = fabric_analysis::StaticComponentIndex::build(&graph)
        .context("failed to build exact shared GraphIR component index")?;
    let connector_catalog = fabric
        .connector_profiles()
        .context("failed to select the design's connector catalog")?;

    let mut report = fabric_validate::validate_all_prepared(&graph_checks, Some(&components));
    report
        .append_checks_checked(
            crate::invariants::check_all_fabricdef_invariants(fabric, &connector_catalog)
                .iter()
                .map(adapt_formal_invariant_violation)
                .collect(),
        )
        .context("failed to append FabricDef invariant findings")?;
    report
        .append_checks_checked(crate::conductor_checks::conductor_checks(fabric))
        .context("failed to append conductor findings")?;
    report
        .append_checks_checked(vec![
            crate::structure_cable_diagnostics::diagnose_structure_cable_length_feasibility(fabric),
        ])
        .context("failed to append cable reach finding")?;
    if let Some(finding) = crate::placement_diagnostics::diagnose_rack_placement_coverage(fabric) {
        report
            .append_checks_checked(vec![finding])
            .context("failed to append rack placement coverage finding")?;
    }
    report
        .append_checks_checked(crate::producer_checks::producer_checks(producer))
        .context("failed to append producer disclosure checks")?;
    let output = consume(DesignValidationReport::new(report));
    drop(components);
    Ok((output?, graph))
}
