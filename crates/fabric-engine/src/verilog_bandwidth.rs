//! Exact configured line-capacity accounting on explicitly authored endpoint sets.
//! This is not optical lane inference, workload throughput or a nonblocking proof.
use crate::verilog_hops::TerminalBindingEvidence;
use anyhow::{ensure, Context, Result};
use fabric_verilog::{
    constraints::{ConstraintObligation, ConstraintProperty as P, ConstraintSet},
    identity::HierarchyPath,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BandwidthConstraints {
    pub scopes: BTreeMap<String, HierarchyPath>,
    pub pins: BTreeMap<String, TerminalBindingEvidence>,
    /// Present exactly when `cells` is nonempty: `MEMBERSHIP_ENCODING`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// Cell-instance members (`RT_BANDWIDTH_DOWNLINK_CELLS` /
    /// `RT_BANDWIDTH_UPLINK_CELLS`), keyed by canonical cell path.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cells: BTreeMap<String, CellMembership>,
}

/// Format of aggregate evidence that carries cell-instance membership. It is written
/// exactly when `cells` is nonempty and is the only accepted token.
pub const MEMBERSHIP_ENCODING: &str = "computwin.aggregate-membership.v1";

/// The members one authored cell instance denotes: exactly the ports it
/// declares in the elaborated netlist, never ports synthesized from names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellMembership {
    /// Producer source location of the cell instance (`document:range`).
    pub source: String,
    /// True for an ordinary HDL hierarchy cell; false for a black-box
    /// Computer/Switch device bound to a specification.
    pub hierarchy: bool,
    /// Every declared netlist port of the cell and its bit width.
    pub ports: BTreeMap<String, usize>,
    /// The pins those ports denote. For a device, each whole declared port.
    /// For a hierarchy cell, in declared port and bit order, the one
    /// Computer/Switch pin inside the cell that each declared port bit reaches.
    pub pins: Vec<String>,
}

/// The words of the aggregate checks, shared by the flat construction and the composed fold of
/// `build::bandwidth` (RT-ARCH-814 step 6a): both tracks name one fault in one way.
pub(crate) mod words {
    pub const NOT_A_CELL: &str = "aggregate bandwidth requires a cell boundary";
    pub const INVALID_CLAUSE: &str = "invalid typed aggregate bandwidth clause";
    pub const BOUNDARY_MISMATCH: &str = "aggregate boundary capture mismatch";
    pub const PIN_MISMATCH: &str = "aggregate pin capture mismatch or unsupported scalar endpoint (Computer/Switch fixed or pool binding required)";
    pub const EMPTY_SET: &str = "aggregate port set must be nonempty";
    pub const DUPLICATE_PIN: &str = "duplicate aggregate pin";
    pub const OUTSIDE_BOUNDARY: &str = "aggregate pin outside typed boundary";
    pub const NO_COMPLETED_ROUTE: &str = "aggregate endpoint has no completed physical route";
    pub const DUPLICATE_ROUTE: &str =
        "duplicate route through aggregate pin aliases or opposite endpoints";
    pub const CONFLICTING_MEMBERSHIP: &str = "conflicting aggregate membership";
    pub const NEEDS_DOWNLINKS: &str = "aggregate requires RT_BANDWIDTH_DOWNLINKS";
    pub const NEEDS_UPLINKS: &str = "aggregate requires RT_BANDWIDTH_UPLINKS";
    pub const NEEDS_BOUND: &str = "aggregate requires RT_MAX_OVERSUBSCRIPTION";
    pub const OVERLAP: &str = "aggregate downlink/uplink sets overlap one completed route";
    pub const BOUND_EXCEEDED: &str =
        "all known configured mode assignments exceed aggregate bandwidth bounds";
    pub const INCOMPLETE: &str = "aggregate bandwidth requires known positive configured link rates; unknown alternatives cannot prove infeasibility";

    pub fn no_modes(pin: &str) -> String {
        format!("aggregate endpoint {pin} declares no modes")
    }
    pub fn protocols(found: &impl std::fmt::Debug) -> String {
        format!("aggregate members must share one protocol; found {found:?}")
    }
}

pub(crate) fn relevant(property: P) -> bool {
    matches!(
        property,
        P::BandwidthDownlinks
            | P::BandwidthUplinks
            | P::BandwidthDownlinkCells
            | P::BandwidthUplinkCells
            | P::MaxOversubscription
    )
}

pub(crate) fn ratio(n: u64, d: u64) -> Result<()> {
    ensure!(
        n > 0 && d > 0,
        "oversubscription numerator and denominator must be positive"
    );
    let (mut a, mut b) = (n, d);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    ensure!(a == 1, "oversubscription ratio must be canonically reduced");
    Ok(())
}

/// Arithmetic is deliberately independent of mode names, port counts and floats.
pub(crate) fn within(
    down: impl Iterator<Item = u64>,
    up: impl Iterator<Item = u64>,
    n: u64,
    d: u64,
) -> Result<bool> {
    ratio(n, d)?;
    let sum = |values: &mut dyn Iterator<Item = u64>| -> Result<u128> {
        let mut total = 0u128;
        for value in values {
            total = total
                .checked_add(u128::from(value))
                .context("aggregate rate sum overflow")?;
        }
        Ok(total)
    };
    let a = sum(&mut down.into_iter())?;
    let b = sum(&mut up.into_iter())?;
    ensure!(
        a > 0 && b > 0,
        "aggregate configured rates must be positive"
    );
    Ok(a.checked_mul(u128::from(d))
        .context("aggregate rate comparison overflow")?
        <= b.checked_mul(u128::from(n))
            .context("aggregate rate comparison overflow")?)
}

/// A cell member's persisted source location names a captured producer input
/// document and a `line.column-line.column` range.
pub(crate) fn validate_member_sources(
    context: &BandwidthConstraints,
    evidence: &fabric_verilog::elaborate::Evidence,
) -> Result<()> {
    validate_member_sources_paths(
        context,
        evidence.inputs.iter().map(|input| input.path.as_path()),
    )
}

pub(crate) fn validate_member_sources_paths<'a>(
    context: &BandwidthConstraints,
    inputs: impl Iterator<Item = &'a std::path::Path> + Clone,
) -> Result<()> {
    for (cell, membership) in &context.cells {
        let (path, range) = membership
            .source
            .rsplit_once(':')
            .with_context(|| format!("aggregate member cell {cell} source has no range"))?;
        ensure!(
            inputs.clone().any(|input| input == std::path::Path::new(path)),
            "aggregate member cell {cell} source document is outside captured producer inputs: {path}"
        );
        let position = |text: &str| {
            text.split_once('.').is_some_and(|(line, column)| {
                line.parse::<u32>().is_ok_and(|l| l > 0) && column.parse::<u32>().is_ok()
            })
        };
        ensure!(
            range
                .split_once('-')
                .is_some_and(|(start, end)| position(start) && position(end)),
            "aggregate member cell {cell} source range is malformed"
        );
    }
    Ok(())
}

/// The failure of a route whose configured rate is unknown or zero, with the clauses it blocks.
pub(crate) fn incomplete_with<'a>(
    clauses: impl IntoIterator<Item = &'a ConstraintObligation>,
    constraints: &ConstraintSet,
) -> anyhow::Error {
    fabric_verilog::constraint_diagnostics::ConstraintFailure::message(
        fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts,
        words::INCOMPLETE,
    )
    .with_obligations(clauses, constraints)
    .into()
}
