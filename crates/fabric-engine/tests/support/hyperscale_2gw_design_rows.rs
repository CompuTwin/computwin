//! The design rows of the full 2GW by formula (RT-ARCH-814 steps 7m part C and 7z), shared by the
//! test that computes the rows stage by stage (`design_rows.rs`) and the positive test of the
//! production build (`verilog_hyperscale_source.rs`): one set of expectations, written once.
//!
//! By formula (`closed_form::FULL`): 32 planes, each a domain of `node_lanes / 32` members; both
//! reachability rows pass; the contract components are the 32 fabric components and 15,360 node
//! racks x 18 NVLink switch islands (two per tray module, 9 modules), none without an endpoint or
//! a switch, so the partitions row is a mismatch; no fabric bridge, one attachment bridge per
//! member lane and one shared segment per cable; no non-uniform tier; the cable row is over its
//! diagnostic budget with two connector ends per cable; no placement row (every top-level device
//! is placed).
#![allow(dead_code)]

use crate::closed_form::{self, Cfg};
use fabric_analysis::check_summary as cs;

/// The devices with no device above them: a node rack holds 18 computers and 9 NVLink switches
/// and, in its leaf racks, 36 shuffle modules a node rack of the row; a row 32 leaf switches; an
/// end-of-row rack its parts; a spine a switch and a frame (the formula of `root_checks.rs`).
pub fn top_level(cfg: &Cfg) -> u128 {
    let node_racks = (cfg.halls * cfg.rows * cfg.racks) as u128;
    let parts = (cfg.pl() * cfg.d()) as u128;
    node_racks * (18 + 9 + 36)
        + (cfg.halls * cfg.rows) as u128 * 32
        + (cfg.halls * cfg.hp() * cfg.er()) as u128 * parts
        + 2 * cfg.spines() as u128
}

/// The compute racks of the full design: `halls x rows x racks`.
pub fn node_racks(cfg: &Cfg) -> u128 {
    (cfg.halls * cfg.rows * cfg.racks) as u128
}

/// The physical cables of the full 2GW, by formula.
pub fn cables(cfg: &Cfg) -> u128 {
    (2 * cfg.node_lanes() + 3 * cfg.uplink_lanes()) as u128 / 4
}

/// Every summary of the full 2GW is the formula's.
pub fn assert_full_2gw_summaries(summaries: &cs::DesignSummaries) {
    let cfg = closed_form::FULL;
    let members = cfg.node_lanes() as u128 / closed_form::PLANES as u128;
    assert_eq!(members, 276_480);
    let node_racks = node_racks(&cfg);
    assert_eq!(node_racks, 15_360);
    let islands = node_racks * (2 * closed_form::MODULES) as u128;
    for reach in [&summaries.full_mesh, &summaries.fabric_only] {
        let cs::ReachabilityOutcome::Reachable(pass) = &reach.outcome else {
            panic!("the reachability row fails: {reach:?}");
        };
        assert_eq!(pass.assessed_total, closed_form::PLANES);
        assert!(pass
            .assessed_sample
            .iter()
            .all(|d| d.count as u128 == members));
        assert_eq!(pass.alone_total, 0);
    }
    let cs::PartitionSummary::Mismatch {
        num_components,
        declared_domains,
        components_without_endpoints_or_switches,
        ..
    } = &summaries.partitions
    else {
        panic!(
            "the partitions row is a mismatch: {:?}",
            summaries.partitions
        );
    };
    assert_eq!(
        *num_components as u128,
        closed_form::PLANES as u128 + islands
    );
    assert_eq!(*declared_domains, closed_form::PLANES);
    assert_eq!(*components_without_endpoints_or_switches, 0);
    let cs::BridgeSummary::Assessed(b) = &summaries.bridges else {
        panic!("the bridges row is assessed");
    };
    let cables = cables(&cfg);
    assert_eq!(b.fabric_total, 0);
    assert_eq!(b.losing_total, 0);
    assert_eq!(
        b.attachment_total as u128,
        closed_form::PLANES as u128 * members
    );
    assert_eq!(b.shared_risk_segments as u128, cables);
    let cs::DegreeSummary::Tiers { non_uniform } = &summaries.degree else {
        panic!("the degree row");
    };
    assert!(non_uniform.is_empty());
    assert_eq!(summaries.cable_reach.connector_ends as u128, 2 * cables);
    assert_eq!(summaries.cable_reach.cables as u128, cables);
    assert!(
        summaries.cable_reach.first.is_none(),
        "over the budget: no first cable"
    );
    // Every top-level device is placed (7h's formula): no row.
    assert_eq!(summaries.placement.placed as u128, top_level(&cfg));
    assert_eq!(summaries.placement.unplaced_total, 0);
    assert!(
        fabric_verify::placement_diagnostics::word_rack_placement_coverage(&summaries.placement)
            .is_none()
    );
}

/// The worded report of the full 2GW: exactly six rows, "3 passed, 1 info, 2 warnings, 0 errors":
/// full mesh and fabric-only pass; `no_partitions` is a warning; `no_bridges` is information;
/// `uniform_degree` passes; `CableLengthFeasibility` is a warning in its over-budget form. Returns
/// the rows' names in report order.
pub fn assert_full_2gw_report(
    summaries: &cs::DesignSummaries,
    disclosures: &fabric_model::disclosures::ProducerDisclosures,
) -> fabric_validate::ValidationReport {
    use fabric_validate::CheckSeverity::{Info, Warning};
    let report = fabric_verify::design_validation::composed_design_report(summaries, disclosures)
        .unwrap()
        .into_display_report()
        .unwrap();
    let total = report.summary();
    assert_eq!(total.total, 6, "{total:?}");
    assert_eq!(total.passed, 3);
    assert_eq!(total.failed_informational, 1);
    assert_eq!(total.failed_warnings, 2);
    assert_eq!(total.failed_errors, 0);
    let rows: Vec<_> = report
        .checks()
        .iter()
        .map(|c| (c.check_name().to_owned(), c.passed, c.severity))
        .collect();
    let expected = [
        ("graph.full_mesh_reachability", true, Info),
        ("graph.fabric_only_reachability", true, Info),
        ("graph.no_partitions", false, Warning),
        ("graph.no_bridges", false, Info),
        ("graph.uniform_degree", true, Info),
        ("verify.CableLengthFeasibility", false, Warning),
    ];
    assert_eq!(rows.len(), expected.len(), "{rows:?}");
    for (row, (name, passed, severity)) in rows.iter().zip(expected) {
        assert_eq!(row.0, name, "{rows:?}");
        assert_eq!(row.1, passed, "{name}");
        if !passed {
            assert_eq!(row.2, severity, "{name}");
        }
    }
    let cable = &report.checks()[5];
    assert!(
        cable.message.contains("diagnostic budget"),
        "the over-budget form: {}",
        cable.message
    );
    assert_eq!(
        cable.details.as_ref().unwrap()["reason"],
        "diagnostic_budget_exceeded"
    );
    report
}
