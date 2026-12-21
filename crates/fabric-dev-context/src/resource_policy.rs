//! Passive trusted policy for configured runtime resource allowances.
use serde::{Deserialize, Serialize};

/// Reporting does not change representation validity or ownership requirements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourcePolicy {
    /// Apply configured resource allowances.
    #[default]
    Enforced,
    /// Preserve configured values as advisory observations.
    ReportOnly,
}

impl ResourcePolicy {
    /// An operative allowance is absent in report-only mode.
    pub fn allowance<T>(self, configured: T) -> Option<T> {
        match self {
            Self::Enforced => Some(configured),
            Self::ReportOnly => None,
        }
    }
}
