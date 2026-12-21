use super::closed_owner::{RoutePhase, ScopeOrder};
use super::{ContractSpec, IsolationFinding, IsolationFindingKind, Kind};
use anyhow::{Context, Result};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct ThresholdFindings {
    pub(super) leading_components: Option<Vec<(String, String)>>,
    pub(super) below: Vec<BelowMinimum>,
    pub(super) failures: Vec<Failure>,
}

#[derive(Clone)]
pub(super) struct BelowMinimum {
    pub(super) connected: u32,
    pub(super) pairs: u64,
    pub(super) sample: [String; 2],
}

impl BelowMinimum {
    pub(super) fn finding(self, contract: &ContractSpec<'_>, k: u32) -> IsolationFinding {
        let [a, b] = &self.sample;
        let count = contract.planes.len();
        let kind = IsolationFindingKind::PairBelowMin;
        let mut found = IsolationFinding::new(
            contract.name,
            contract.severity,
            kind,
            contract.planes.clone(),
            format!(
                "{}: {a} <-> {b} is connected in {} of {count} planes, \
                 below min_planes {k} ({} pair(s) are connected in {})",
                kind.as_str(),
                self.connected,
                self.pairs,
                self.connected
            ),
        );
        found.sample_pair = self.sample.into();
        found.connected_planes = Some(self.connected);
        found.plane_count = Some(count as u32);
        found.min_planes = Some(k);
        found.count_of_pairs = Some(self.pairs);
        found
    }
}

/// The original judge visits all switches by path, then link elements by their first
/// occurrence in the plane's ordered route rows. A reported crossbar can be a switch cut.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum FailureOrder {
    Switch,
    Element {
        first_plane: usize,
        phase: RoutePhase,
    },
}

#[derive(Clone)]
pub(super) struct Failure {
    pub(super) order: FailureOrder,
    pub(super) kind: Kind,
    pub(super) name: String,
    pub(super) planes: Vec<String>,
    pub(super) lost: Vec<String>,
    pub(super) remaining: Vec<String>,
    pub(super) sample: [String; 2],
    pub(super) affected: u64,
    pub(super) over_max: bool,
    pub(super) below_min: bool,
}

impl Failure {
    pub(super) fn finding(self, contract: &ContractSpec<'_>) -> IsolationFinding {
        let [a, b] = &self.sample;
        let mut clause = Vec::new();
        if let Some(m) = contract.max_planes_lost.filter(|_| self.over_max) {
            clause.push(format!("max_planes_lost {m}"));
        }
        if let Some(k) = contract.min_planes.filter(|_| self.below_min) {
            clause.push(format!("min_planes {k}"));
        }
        let kind = IsolationFindingKind::SingleFailure;
        let mut found = IsolationFinding::new(
            contract.name,
            contract.severity,
            kind,
            self.planes,
            format!(
                "{}: failing {} {} loses planes {} for {a} <-> {b} (connected in \
                 {} of {} planes after the failure; violates {}); {} pair(s) affected",
                kind.as_str(),
                self.kind.name(),
                self.name,
                self.lost.join(", "),
                self.remaining.len(),
                contract.planes.len(),
                clause.join(" and "),
                self.affected,
            ),
        );
        found.element = Some(self.name);
        found.element_kind = Some(self.kind.name().to_owned());
        found.planes_lost = self.lost;
        found.remaining_planes = self.remaining;
        found.sample_pair = self.sample.into();
        found.min_planes = contract.min_planes;
        found.max_planes_lost = contract.max_planes_lost;
        found.pairs_affected = Some(self.affected);
        found
    }
}

impl ThresholdFindings {
    pub(super) fn len(&self) -> usize {
        self.below.len() + self.failures.len()
    }

    pub(super) fn has_panel_failures(&self) -> bool {
        self.failures.iter().any(|failure| {
            matches!(
                failure.order,
                FailureOrder::Element {
                    phase: RoutePhase::Panel,
                    ..
                }
            )
        })
    }

    pub(super) fn place(
        mut self,
        contract: &ContractSpec<'_>,
        order: &ScopeOrder<'_>,
        cross_pairs: u64,
        first_endpoint: Option<&str>,
        findings: &mut Vec<IsolationFinding>,
    ) -> Result<()> {
        let scopes = &order.first;
        if let Some(k) = contract.min_planes {
            for group in &mut self.below {
                group.pairs = group
                    .pairs
                    .checked_mul(order.count)
                    .context("scoped plane group count overflowed")?;
                for endpoint in &mut group.sample {
                    endpoint.insert_str(0, &scopes[0]);
                }
            }
            if k > 0 && cross_pairs > 0 {
                let endpoint = first_endpoint.context("scoped plane endpoints are missing")?;
                // In signature order, an endpoint's class precedes its counterpart in
                // any later scope. Both signatures have empty entries in the same planes
                // and then component IDs in disjoint, increasing scope intervals.
                // Therefore the first named endpoint of the first two scopes gives the
                // least oriented cross-scope sample. Preserve the local orientation too.
                let sample = [
                    format!("{}{endpoint}", scopes[0]),
                    format!("{}{endpoint}", scopes[1]),
                ];
                match self.below.first_mut().filter(|group| group.connected == 0) {
                    Some(group) => {
                        group.pairs = group
                            .pairs
                            .checked_add(cross_pairs)
                            .context("scoped plane group count overflowed")?;
                        if sample < group.sample {
                            group.sample = sample;
                        }
                    }
                    None => self.below.insert(
                        0,
                        BelowMinimum {
                            connected: 0,
                            pairs: cross_pairs,
                            sample,
                        },
                    ),
                }
            }
            findings.extend(
                self.below
                    .into_iter()
                    .map(|group| group.finding(contract, k)),
            );
        }
        let mut ordered = BTreeMap::<_, Vec<_>>::new();
        for failure in self.failures {
            ordered.entry(failure.order).or_default().push(failure);
        }
        for (rank, rows) in ordered {
            let phase = match rank {
                FailureOrder::Switch => RoutePhase::Direct,
                FailureOrder::Element { phase, .. } => phase,
            };
            for scope in order.for_phase(phase) {
                for row in &rows {
                    let mut row = row.clone();
                    row.name.insert_str(0, &scope);
                    for endpoint in &mut row.sample {
                        endpoint.insert_str(0, &scope);
                    }
                    findings.push(row.finding(contract));
                }
            }
        }
        Ok(())
    }
}
