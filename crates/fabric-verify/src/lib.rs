pub use fabric_validate::{
    conductor_checks, placement_diagnostics, producer_checks, structure_cable_diagnostics,
};
pub mod design_validation;
pub mod generators;
pub mod invariants;

/// Enumerate formal and exact checks reachable from production verification.
///
/// Names remain owned by the formal descriptor constants and the diagnostic
/// modules that emit them.
pub fn production_check_descriptors() -> impl Iterator<Item = fabric_validate::CheckDescriptor> {
    invariants::fabricdef_invariant_check_descriptors()
        .chain(std::iter::once(
            structure_cable_diagnostics::CABLE_LENGTH_FEASIBILITY_CHECK,
        ))
        .chain(std::iter::once(
            placement_diagnostics::RACK_PLACEMENT_COVERAGE_CHECK,
        ))
        .chain([
            producer_checks::ISOLATION_INDEPENDENCE_CHECK,
            producer_checks::POWER_BUDGET_NEAR_CAP_CHECK,
        ])
        .chain(conductor_checks::CONDUCTOR_CHECK_DESCRIPTORS)
}
