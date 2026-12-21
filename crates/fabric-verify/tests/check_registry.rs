use std::collections::BTreeSet;

use fabric_validate::PipelineStage;
use fabric_verify::invariants::{
    fabricdef_invariant_check_descriptors, ALL_INVARIANT_CHECK_DESCRIPTORS,
};
use fabric_verify::placement_diagnostics::RACK_PLACEMENT_COVERAGE_CHECK;
use fabric_verify::production_check_descriptors;
use fabric_verify::structure_cable_diagnostics::CABLE_LENGTH_FEASIBILITY_CHECK;

#[test]
fn production_registry_is_unique_and_complete() {
    let descriptors = production_check_descriptors().collect::<Vec<_>>();
    let names = descriptors
        .iter()
        .map(|descriptor| descriptor.name())
        .collect::<BTreeSet<_>>();

    assert_eq!(
        descriptors.len(),
        names.len(),
        "formal and diagnostic verifier checks must have unique production identities"
    );
    assert_eq!(
        fabricdef_invariant_check_descriptors().count(),
        19,
        "the production FabricDef batch owns E1-E4, E6-E8, MK0-MK6, and R1-R5"
    );
    assert_eq!(
        descriptors.len(),
        27,
        "production verification is the 19 formal invariants plus the cable reach, rack placement coverage, isolation independence and power near-cap diagnostics, and the four conductor rules (P1, P2, P3, MK7)"
    );
    for rule in [
        "P1:DownstreamPowerBudget",
        "P2:PowerLinkCompatibility",
        "P3:PowerLoadSourced",
        "MK7:ConnectorMating",
    ] {
        assert!(names.contains(rule), "{rule}");
    }
    assert!(names.contains("verify.IsolationIndependence"));
    assert!(names.contains("verify.PowerBudgetNearCap"));
    assert_eq!(
        fabric_verify::producer_checks::ISOLATION_INDEPENDENCE_CHECK.stage(),
        PipelineStage::Structure
    );
    assert_eq!(
        fabric_verify::producer_checks::POWER_BUDGET_NEAR_CAP_CHECK.stage(),
        PipelineStage::Structure
    );
    assert!(names.contains("verify.CableLengthFeasibility"));
    assert!(names.contains("verify.RackPlacementCoverage"));
    assert_eq!(RACK_PLACEMENT_COVERAGE_CHECK.stage(), PipelineStage::Graph);
    assert_eq!(
        CABLE_LENGTH_FEASIBILITY_CHECK.stage(),
        PipelineStage::Graph,
        "the diagnostic is a graph-stage check"
    );
}

#[test]
fn formal_registry_contains_every_production_batch_identity() {
    let names = fabricdef_invariant_check_descriptors()
        .map(|descriptor| descriptor.name())
        .collect::<BTreeSet<_>>();

    assert_eq!(
        names,
        BTreeSet::from([
            "E1:PortAllocationUnique",
            "E2:NicCoverage",
            "E3:ConnectorIdUnique",
            "E4:PanelPortConservation",
            "E6:MediumPreservation",
            "E7:NonEmptyOutput",
            "E8:CableLengthPositive",
            "MK0:NoSentinelCables",
            "MK1:MateKeyPairing",
            "MK2:ConnectorCapacity",
            "MK3:ConnectorCapacityMatch",
            "MK4:ConnectorMediumMatch",
            "MK5:CableCount",
            "MK6:ConnectionStrandsMatch",
            "R1:ThroughPanelLength",
            "R2:DirectLength",
            "R3:PanelCapacity",
            "R4:PanelBalance",
            "R5:RouteCompleteness",
        ])
    );
}

#[test]
fn opt_in_formal_checks_are_owned_but_not_cli_production_targets() {
    let all_names = ALL_INVARIANT_CHECK_DESCRIPTORS
        .iter()
        .map(|descriptor| descriptor.name())
        .collect::<BTreeSet<_>>();
    let production_names = production_check_descriptors()
        .map(|descriptor| descriptor.name())
        .collect::<BTreeSet<_>>();

    assert!(all_names.contains("C7:NicCoverageGraph"));
    assert!(
        !production_names.contains("C7:NicCoverageGraph"),
        "the CLI never calls assert_nic_coverage_graph; accepting it would create a vacuous policy target"
    );
}
