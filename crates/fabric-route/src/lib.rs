//! Router-agnostic routing harness (RT-ARCH-796).
//!
//! CompuTwin states what must be true, a user-chosen router produces a
//! result, and this crate checks the result. Coordinates and lengths are exact
//! integer nanometers. External routers run as user-installed processes; none
//! is bundled.

pub mod check;
pub mod connectivity;
pub mod contract;
pub mod geometry;
pub mod harness;
pub mod plane_fill;
pub mod router;
pub mod rules;
pub mod sexpr;
pub mod specctra;
pub mod units;

pub use check::{check, CheckSummary, Finding, LinkCheck, LinkStatus, ModelCheck};
pub use connectivity::{analyze, analyze_with, blocked_pins, copper_pin_islands, BlockedPin};
pub use contract::{
    Connectivity, Enforcement, FileIdentity, LengthBudget, LinkObligation, MatchedGroup, NetRoute,
    PathwayLimit, Provenance, RouteJob, RouteResult, RouterCapabilities, Unrouted,
};
pub use harness::{run_harness, HarnessAttempt, HarnessOutcome, HarnessReport};
pub use plane_fill::PlaneModel;
pub use router::{Freerouting, Router, RouterRun, RouterSettings};
pub use rules::{measure_rules, ClearanceViolation, ClosestSpacing, NarrowTrack, RuleReport};
pub use specctra::{parse_dsn, parse_ses, Dsn, RoutedCopper};
pub use units::{Nm, Point};

/// Every failure in this crate.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RouteError {
    #[error("parse error: {0}")]
    Parse(String),
    #[error("value is not exact: {0}")]
    NotExact(String),
    #[error("value out of range: {0}")]
    OutOfRange(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("invalid route job: {0}")]
    InvalidJob(String),
    /// The board file is not the bytes the job names: it changed after the
    /// harness verified it. The words are those of the start-of-attempt check.
    #[error("invalid route job: {0}")]
    BoardChanged(String),
    #[error("i/o error: {0}")]
    Io(String),
    #[error("router failed: {0}")]
    Router(String),
}
