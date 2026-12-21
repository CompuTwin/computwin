//! Authored power budgets (RT-ARCH-746, RT-ARCH-765): the persisted
//! assessments of `RT_POWER_MEMBERS` / `RT_MAX_POWER_MILLIWATTS`, and the one
//! near-cap verdict every report renders.
use serde::{Deserialize, Serialize};

/// Basis of an authored power fact; neither basis is measured workload consumption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerBasis {
    /// Authored configured accounting envelope for this entire component.
    Configured,
    /// Authored rated power for this entire component.
    Rated,
}

impl PowerBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Rated => "rated",
        }
    }
}

/// The members of a budget that share a specification and a power fact: one row, never one per
/// member (RT-ARCH-1019). `cell` is the first member in path order; `power_milliwatts` is each
/// member's power, so the group draws `count * power_milliwatts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerMemberAssessment {
    pub cell: String,
    pub specification: String,
    pub count: u64,
    pub power_milliwatts: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerBudgetAssessment {
    pub scope: String,
    pub basis: PowerBasis,
    pub members: Vec<PowerMemberAssessment>,
    pub used_milliwatts: u64,
    pub effective_cap_milliwatts: u64,
    /// How many placements of the term that authored the scope have this budget (the scope names
    /// the first). A budget outside any repeated block has one.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub placements: u64,
}

fn one() -> u64 {
    1
}

fn is_one(value: &u64) -> bool {
    *value == 1
}

/// Share of a power cap above which a budget is reported as near its cap.
/// A reporting heuristic, not a sourced hardware rating: use strictly above
/// this share of the cap is flagged, exactly this share is not.
pub const POWER_BUDGET_NEAR_CAP_PERCENT: u64 = 80;

/// One budget as every report shows it: used power, cap, headroom, percent of
/// cap and the near-cap verdict, computed once and exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerBudgetDisclosure {
    pub scope: String,
    pub basis: PowerBasis,
    pub used_milliwatts: u64,
    pub effective_cap_milliwatts: u64,
    pub headroom_milliwatts: u64,
    /// Used power as tenths of a percent of the cap, rounded up, so the
    /// printed one-decimal value is above the threshold exactly when the
    /// budget is near its cap, and use is never understated. Capped at 999
    /// while any headroom is left, so only a full budget reads 100.0%. 0 for
    /// a 0 cap.
    pub percent_of_cap_tenths: u64,
    pub near_cap_threshold_percent: u64,
    /// `used * 100 > cap * near_cap_threshold_percent`, exactly.
    pub near_cap: bool,
    /// Number of placements with this budget. The scope names the first.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub placements: u64,
}

impl PowerBudgetDisclosure {
    /// The verdict for one assessed budget, in u128 so no product overflows.
    /// A budget over its cap is rejected: admission never accepts one.
    pub fn assess(budget: &PowerBudgetAssessment) -> anyhow::Result<Self> {
        let used = u128::from(budget.used_milliwatts);
        let cap = u128::from(budget.effective_cap_milliwatts);
        anyhow::ensure!(
            used <= cap,
            "power budget {} uses {} mW, over its {} mW cap",
            budget.scope,
            budget.used_milliwatts,
            budget.effective_cap_milliwatts
        );
        anyhow::ensure!(
            budget.placements > 0,
            "power budget {} has no placement",
            budget.scope
        );
        let threshold = POWER_BUDGET_NEAR_CAP_PERCENT;
        let tenths = if cap == 0 {
            0
        } else if used < cap {
            // Rounded up, but a budget with headroom left never reads 100.0%.
            (used * 1000).div_ceil(cap).min(999)
        } else {
            1000
        };
        Ok(Self {
            scope: budget.scope.clone(),
            basis: budget.basis,
            used_milliwatts: budget.used_milliwatts,
            effective_cap_milliwatts: budget.effective_cap_milliwatts,
            headroom_milliwatts: budget.effective_cap_milliwatts - budget.used_milliwatts,
            // At most 1000, since used <= cap.
            percent_of_cap_tenths: tenths as u64,
            near_cap_threshold_percent: threshold,
            near_cap: used * 100 > cap * u128::from(threshold),
            placements: budget.placements,
        })
    }

    /// One report line: used and cap in one unit chosen from the cap, the
    /// percent of cap with one decimal, headroom and basis, and the near-cap
    /// marker.
    pub fn line(&self) -> String {
        let (divisor, unit) = match self.effective_cap_milliwatts {
            cap if cap >= 10_000_000_000 => (1e9, "MW"),
            cap if cap >= 10_000_000 => (1e6, "kW"),
            _ => (1e3, "W"),
        };
        let scope = if self.placements == 1 {
            self.scope.clone()
        } else {
            format!("{} ({} placements)", self.scope, self.placements)
        };
        format!(
            "  {} {}  {:.2} {unit} of {:.2} {unit} ({}.{}%, {:.2} {unit} headroom, {}){}",
            if self.near_cap { "⚠" } else { "✓" },
            scope,
            self.used_milliwatts as f64 / divisor,
            self.effective_cap_milliwatts as f64 / divisor,
            self.percent_of_cap_tenths / 10,
            self.percent_of_cap_tenths % 10,
            self.headroom_milliwatts as f64 / divisor,
            self.basis.as_str(),
            if self.near_cap {
                format!("  above {}% of cap", self.near_cap_threshold_percent)
            } else {
                String::new()
            }
        )
    }
}

/// The "Power budgets:" block, one line per budget; empty without budgets.
pub fn lines(budgets: &[PowerBudgetDisclosure]) -> Vec<String> {
    if budgets.is_empty() {
        return Vec::new();
    }
    std::iter::once("Power budgets:".to_owned())
        .chain(budgets.iter().map(PowerBudgetDisclosure::line))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assess(used: u64, cap: u64) -> anyhow::Result<PowerBudgetDisclosure> {
        PowerBudgetDisclosure::assess(&PowerBudgetAssessment {
            scope: "s".into(),
            basis: PowerBasis::Configured,
            members: Vec::new(),
            used_milliwatts: used,
            effective_cap_milliwatts: cap,
            placements: 1,
        })
    }

    #[test]
    fn near_cap_verdict_is_exact_at_the_boundary_and_never_overflows() {
        let at = assess(80, 100).unwrap();
        assert!(!at.near_cap);
        assert_eq!(at.percent_of_cap_tenths, 800);
        let above = assess(8001, 10000).unwrap();
        assert!(above.near_cap);
        assert_eq!(above.percent_of_cap_tenths, 801);
        let full = assess(u64::MAX, u64::MAX).unwrap();
        assert!(full.near_cap);
        assert_eq!(full.percent_of_cap_tenths, 1000);
        assert_eq!(full.headroom_milliwatts, 0);
        let empty = assess(0, 0).unwrap();
        assert!(!empty.near_cap);
        assert_eq!(empty.percent_of_cap_tenths, 0);
        assert!(assess(2, 1).is_err());
    }

    /// Rounding up must never print 100.0% for a budget with headroom left.
    #[test]
    fn a_budget_under_its_cap_never_prints_full() {
        let almost = assess(9999, 10000).unwrap();
        assert_eq!(almost.percent_of_cap_tenths, 999);
        assert!(almost.line().contains("(99.9%,"), "{}", almost.line());
        let huge = assess(u64::MAX - 1, u64::MAX).unwrap();
        assert_eq!(huge.percent_of_cap_tenths, 999);
        let full = assess(10000, 10000).unwrap();
        assert!(full.line().contains("(100.0%,"), "{}", full.line());
    }
}
