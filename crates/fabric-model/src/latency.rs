//! The latency bound of a reachability domain (RT-ARCH-818): the persisted per domain results of
//! the check, grouped by path class.
//!
//! Latency is whole picoseconds, held internally in half-picoseconds so the two internal edges of
//! a forwarding device each carry exactly half of its figure. A cable's propagation delay is
//! rounded up to the picosecond per cable; nothing is rounded in favour of a path. A domain's
//! worst latency is the largest of the lowest latencies between two of its terminals, and is
//! reported in picoseconds rounded up from the exact half-picoseconds.
//!
//! Three states, as the optical budget has them: within the bound, over it (the stated figures
//! alone exceed it, whatever the unstated ones are), and unknown (not over, and at least one
//! figure in the part of the fabric the domain reaches is unstated). Unknown is never a pass.
//! The constraint mode is the one of RT-ARCH-817 ([`crate::optical::ConstraintMode`]).
use crate::optical::ConstraintMode;
use serde::{Deserialize, Serialize};

/// Half-picoseconds in a picosecond.
pub const HALVES_PER_PS: u64 = 2;

/// Whole picoseconds from half-picoseconds, rounded up.
pub const fn ceil_ps(half_ps: u64) -> u64 {
    half_ps.div_ceil(HALVES_PER_PS)
}

/// The state of a domain's latency bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LatencyState {
    /// Every figure is stated and every pair is within the bound.
    WithinBound,
    /// The figures that are stated alone put a pair over the bound; true whatever the unstated
    /// figures are.
    OverBound,
    /// Not over the bound, and at least one figure the domain reaches is unstated. Never a pass.
    Unknown,
    /// A spread that was not assessed (the domain is too large for the flat check); the reason is
    /// in the spread. Never a pass.
    NotAssessed,
}

impl LatencyState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WithinBound => "within_bound",
            Self::OverBound => "over_bound",
            Self::Unknown => "unknown",
            Self::NotAssessed => "not_assessed",
        }
    }
}

/// What a step of a path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LatencyStepKind {
    /// The device a path starts or ends on.
    End,
    /// A forwarding device crossed from one port to another.
    Device,
    /// A cable.
    Cable,
    /// A passive part (panel, shuffle part, breakout cassette) crossed.
    Panel,
    /// A link inside a modelled device.
    InternalLink,
}

/// One step of a path class: a part by its specification.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatencyStep {
    pub kind: LatencyStepKind,
    pub specification: String,
}

/// One component's contribution to a path, in path order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatencyContribution {
    /// The part's specification.
    pub component: String,
    /// The part itself (a cable's link, a device or panel instance path).
    pub instance: String,
    /// `propagation_delay`, `internal_latency`, `forwarding_latency` or `optic_latency`.
    pub term: String,
    /// The contribution in half-picoseconds (exact).
    pub latency_half_ps: u64,
    /// The contribution in whole picoseconds, rounded up.
    pub latency_ps: u64,
}

/// A figure no component states, in the part of the fabric a domain reaches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatencyUnstated {
    /// The specification (with the mode, where the figure is per mode).
    pub component: String,
    pub term: String,
    /// How many parts of the design lack it.
    pub instances: u64,
    /// The first of them in design order (RT-ARCH-1007): the natural order of the cell names,
    /// component by component. A device is the first by its path; a connection is the one whose
    /// lowest hub end is first, then its other end, then its name, written source first.
    pub example: String,
}

/// The terminal pairs of one domain whose lowest-latency path is the same sequence of
/// specifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatencyClass {
    /// The path as a sequence of specifications, from the end that sorts first.
    pub path: Vec<LatencyStep>,
    /// Terminal pairs whose lowest-latency path has this class.
    pub pairs: u64,
    /// The largest lowest latency of any pair of the class, in half-picoseconds.
    pub worst_half_ps: u64,
    pub worst_ps: u64,
    /// The pair that has it (the first by terminal order when several do).
    pub worst_pair: (String, String),
    /// Each component's contribution along that pair's path, in order.
    pub contributions: Vec<LatencyContribution>,
}

/// A component whose contribution differs between the slowest and the fastest path of a spread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpreadDifference {
    /// The part's specification and the term of its figure.
    pub component: String,
    pub term: String,
    /// What the component contributes in all along the slowest path and along the fastest, in
    /// half-picoseconds (exact) and in whole picoseconds (rounded up).
    pub slow_half_ps: u64,
    pub fast_half_ps: u64,
    pub slow_ps: u64,
    pub fast_ps: u64,
    /// The parts of the component that are on one path and not on the other (a trunk to one
    /// spine hall against a trunk to another), by instance.
    pub slow_instances: Vec<String>,
    pub fast_instances: Vec<String>,
}

/// One group of the pair spread: the pairs whose fastest paths cross the same number of
/// forwarding devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairGroup {
    pub switch_crossings: u32,
    pub pairs: u64,
    /// The smallest and the largest fastest-path latency of the group, in half-picoseconds.
    pub least_half_ps: u64,
    pub most_half_ps: u64,
}

/// A latency spread of a domain (RT-ARCH-818): the path spread (per pair of terminals, over every
/// minimum-hop path, the largest latency minus the smallest; the domain's is the largest over
/// pairs) or the pair spread (over pairs that cross the same number of forwarding devices, the
/// largest fastest-path latency minus the smallest; the domain's is the largest over groups).
/// A spread is reported whenever the domain is assessed; `max_ps` and `margin_ps` only when a
/// bound is authored. There is no over-bound shortcut for an unknown spread: a difference of two
/// lower bounds is not a lower bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spread {
    /// Within, over, unknown or not assessed. With no bound authored, within means every figure
    /// that the spread reads is stated.
    pub state: LatencyState,
    /// The bound in picoseconds (the smallest clause), when one is authored.
    pub max_ps: Option<u64>,
    /// The largest spread, in half-picoseconds and picoseconds (rounded up); 0 when the state is
    /// unknown or not assessed (a difference of lower bounds is not a figure).
    pub worst_half_ps: u64,
    pub worst_ps: u64,
    /// `max_ps - worst_ps`, negative when over; absent when unbounded, unknown or not assessed.
    pub margin_ps: Option<i64>,
    /// The pair with the largest spread (path spread), or the pair of the group with the largest
    /// fastest-path latency (pair spread). Empty strings when none.
    pub slow: (String, String),
    /// The pair with the smallest fastest-path latency of the group (pair spread only).
    pub fast: Option<(String, String)>,
    /// How many forwarding devices the compared fastest paths cross (pair spread only).
    pub switch_crossings: Option<u32>,
    /// The slowest and the fastest path (between `slow` for the path spread; of `slow` and `fast`
    /// for the pair spread).
    pub slow_path: Vec<LatencyStep>,
    pub fast_path: Vec<LatencyStep>,
    /// The components whose contribution differs between the two paths.
    pub differs: Vec<SpreadDifference>,
    /// Pair spread: every group.
    pub groups: Vec<PairGroup>,
    /// Unknown: the unstated figures on a path the spread reads, by component and term.
    pub unstated: Vec<LatencyUnstated>,
    /// Not assessed: why.
    pub reason: Option<String>,
}

impl Spread {
    /// The finding of a spread over its bound; `what` is `path spread` or `pair spread`.
    pub fn over_bound_message(&self, domain: &str, what: &str) -> String {
        let differs = self
            .differs
            .iter()
            .map(|d| {
                format!(
                    "{} {} {} ps on the slowest path, {} ps on the fastest",
                    d.component, d.term, d.slow_ps, d.fast_ps
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let pair = match &self.fast {
            Some(fast) => format!(
                "{} -> {} against {} -> {}, each crossing {} forwarding devices",
                self.slow.0,
                self.slow.1,
                fast.0,
                fast.1,
                self.switch_crossings.unwrap_or(0)
            ),
            None => format!("{} -> {}", self.slow.0, self.slow.1),
        };
        let max = self.max_ps.unwrap_or(0);
        format!(
            "latency domain {domain}: {what} of {pair} is {} ps, over the bound of {max} ps by {} ps (differs: {differs})",
            self.worst_ps,
            self.worst_ps.saturating_sub(max),
        )
    }
}

/// The result for one reachability domain with a latency property.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatencyDomain {
    /// The domain key (`domain:<name>`, or a cell path).
    pub domain: String,
    /// The clauses that bound it, as authored.
    pub origins: String,
    /// Whether `RT_MAX_LATENCY_PS` is authored. A domain that carries only a spread bound is
    /// assessed without one: `max_ps` is then 0, `margin_ps` is absent and the state is
    /// `within_bound` when every figure the domain reaches is stated, else `unknown`, with
    /// nothing to be over.
    pub bounded: bool,
    /// The bound, in picoseconds: the smallest clause.
    pub max_ps: u64,
    /// The terminals of one instance of the domain.
    pub terminals: u64,
    /// The domains this result stands for: 1 for a domain of its own; a class of domains whose
    /// instances are alike (a declaration repeated at the placements of a block that lets no lane
    /// out) is one result with the count of its instances (RT-ARCH-1043).
    pub instances: u64,
    pub state: LatencyState,
    /// Whether every figure is stated, so the worst latency is exact; when it is not, the worst
    /// latency is a lower bound (every unstated figure counted as zero).
    pub exact: bool,
    /// The largest lowest latency between two terminals, in half-picoseconds and picoseconds.
    pub worst_half_ps: u64,
    pub worst_ps: u64,
    /// The two furthest terminals.
    pub furthest: (String, String),
    /// `max_ps - worst_ps`: the margin, or the shortfall when negative (at least that, when the
    /// result is not exact). Absent when the state is unknown.
    pub margin_ps: Option<i64>,
    /// One row per path class, the class of the furthest pair first, then by worst latency.
    pub classes: Vec<LatencyClass>,
    /// The unstated figures the domain reaches, by component and term.
    pub unstated: Vec<LatencyUnstated>,
    /// The path spread (`RT_MAX_LATENCY_PATH_SPREAD_PS`) and the pair spread
    /// (`RT_MAX_LATENCY_PAIR_SPREAD_PS`); both reported whenever the domain is assessed.
    pub path_spread: Option<Spread>,
    pub pair_spread: Option<Spread>,
}

impl LatencyDomain {
    /// The findings of the spreads over their bounds, each as `(what, spread)`.
    pub fn over_spreads(&self) -> impl Iterator<Item = (&'static str, &Spread)> {
        [
            ("path spread", self.path_spread.as_ref()),
            ("pair spread", self.pair_spread.as_ref()),
        ]
        .into_iter()
        .filter_map(|(what, spread)| Some((what, spread?)))
        .filter(|(_, spread)| spread.state == LatencyState::OverBound)
    }

    /// The spreads with an authored bound that could not be assessed (under `warn`; under
    /// `strict` that is a build error).
    pub fn not_assessed_spreads(&self) -> impl Iterator<Item = (&'static str, &Spread)> {
        [
            ("path spread", self.path_spread.as_ref()),
            ("pair spread", self.pair_spread.as_ref()),
        ]
        .into_iter()
        .filter_map(|(what, spread)| Some((what, spread?)))
        .filter(|(_, spread)| spread.state == LatencyState::NotAssessed && spread.max_ps.is_some())
    }

    /// Whether the bound or a spread is over its bound, or a bounded spread was not assessed.
    pub fn has_finding(&self) -> bool {
        self.bounded && self.state == LatencyState::OverBound
            || self.over_spreads().next().is_some()
            || self.not_assessed_spreads().next().is_some()
    }

    /// The finding of a domain over its bound.
    pub fn over_bound_message(&self) -> String {
        let class = &self.classes[0];
        let parts = class
            .contributions
            .iter()
            .map(|c| format!("{} {} {} ps", c.component, c.term, c.latency_ps))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "latency domain {}: {} -> {} takes {}{} ps, over the bound of {} ps by {} ps ({parts})",
            self.domain,
            self.furthest.0,
            self.furthest.1,
            if self.exact { "" } else { "at least " },
            self.worst_ps,
            self.max_ps,
            self.worst_ps.saturating_sub(self.max_ps),
        )
    }
}

/// The latency bounds of a finished model and the constraint mode it was built under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatencyBounds {
    pub constraints: ConstraintMode,
    pub domains: Vec<LatencyDomain>,
}

impl LatencyBounds {
    pub fn none(constraints: ConstraintMode) -> Self {
        Self {
            constraints,
            domains: Vec::new(),
        }
    }

    /// The domains whose stated figures alone exceed their bound.
    pub fn over_bound(&self) -> impl Iterator<Item = &LatencyDomain> {
        self.domains
            .iter()
            .filter(|domain| domain.bounded && domain.state == LatencyState::OverBound)
    }

    /// The domains where the bound or a spread is over its bound.
    pub fn findings(&self) -> impl Iterator<Item = &LatencyDomain> {
        self.domains.iter().filter(|domain| domain.has_finding())
    }

    /// Every finding as a message, the bound's first, then each spread's.
    pub fn messages(&self) -> Vec<String> {
        let mut out = Vec::new();
        for domain in &self.domains {
            if domain.bounded && domain.state == LatencyState::OverBound {
                out.push(domain.over_bound_message());
            }
            for (what, spread) in domain.over_spreads() {
                out.push(spread.over_bound_message(&domain.domain, what));
            }
            for (what, spread) in domain.not_assessed_spreads() {
                out.push(format!(
                    "latency domain {}: {what} bound of {} ps is not assessed: {}",
                    domain.domain,
                    spread.max_ps.unwrap_or(0),
                    spread.reason.as_deref().unwrap_or("not assessed")
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::ceil_ps;

    #[test]
    fn half_picoseconds_round_up_to_a_picosecond() {
        assert_eq!(ceil_ps(0), 0);
        assert_eq!(ceil_ps(1), 1);
        assert_eq!(ceil_ps(2), 1);
        assert_eq!(ceil_ps(3), 2);
    }
}
