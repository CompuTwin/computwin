//! Host scheduling and hangs are environment failures, never design verdicts.
use std::time::Duration;

pub const DEFAULT_WATCHDOG: Duration = Duration::from_secs(300);

/// An interrupted evaluation says nothing about feasibility or deterministic budgets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchdogExpired {
    pub stage: String,
    pub elapsed: Duration,
    pub configured: Duration,
}
impl std::fmt::Display for WatchdogExpired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} watchdog expired (time: observed={}ms configured={}ms); environment failure, no design verdict",
            self.stage, self.elapsed.as_millis(), self.configured.as_millis())
    }
}
impl std::error::Error for WatchdogExpired {}
