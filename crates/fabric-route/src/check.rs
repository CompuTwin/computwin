//! Check a routed result against a route job.
//!
//! Each link is `passed`, `failed` (open, over budget, or skew exceeded) or
//! `unassessed`. Nothing missing is ever reported as passed: a link whose
//! nets are absent from the result, or a result routed on a different board
//! than the job names, is unassessed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::contract::{Connectivity, NetRoute, RouteJob, RouteResult};
use crate::rules::RuleReport;
use crate::specctra::PinRef;
use crate::units::Nm;

pub const CHECK_FORMAT: &str = "computwin.route-check.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkStatus {
    Passed,
    Unassessed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Finding {
    Open {
        net: String,
        islands: Vec<Vec<PinRef>>,
    },
    OverBudget {
        net: String,
        routed: Nm,
        budget: Nm,
    },
    SkewExceeded {
        group: String,
        skew: Nm,
        max_skew: Nm,
        longest_net: String,
        shortest_net: String,
    },
    Unassessed {
        reason: String,
    },
}

impl Finding {
    fn status(&self) -> LinkStatus {
        match self {
            Finding::Unassessed { .. } => LinkStatus::Unassessed,
            _ => LinkStatus::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkCheck {
    pub link: String,
    pub status: LinkStatus,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSummary {
    pub passed: usize,
    pub failed: usize,
    pub unassessed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelCheck {
    pub format: String,
    pub job_board_sha256: String,
    pub result_board_sha256: String,
    pub links: Vec<LinkCheck>,
    pub summary: CheckSummary,
    /// The routed result's widths and clearances against the board rules.
    /// Reported beside the links; they do not change a link's status.
    pub rules: RuleReport,
}

impl ModelCheck {
    pub fn all_passed(&self) -> bool {
        !self.links.is_empty() && self.links.iter().all(|l| l.status == LinkStatus::Passed)
    }
}

/// Check `result` against `job`.
pub fn check(job: &RouteJob, result: &RouteResult) -> ModelCheck {
    let digest_matches = job.board.sha256 == result.board_sha256;
    let mut findings: BTreeMap<&str, Vec<Finding>> = BTreeMap::new();

    for link in &job.links {
        let out = findings.entry(link.id.as_str()).or_default();
        if !digest_matches {
            out.push(Finding::Unassessed {
                reason: format!(
                    "result was routed on board {} but the job names board {}",
                    short(&result.board_sha256),
                    short(&job.board.sha256)
                ),
            });
            continue;
        }
        for net in &link.nets {
            match result.net(net) {
                None => out.push(Finding::Unassessed {
                    reason: format!("net '{net}' is absent from the routed result"),
                }),
                Some(route) => match &route.connectivity {
                    Connectivity::Open { islands, .. } => out.push(Finding::Open {
                        net: net.clone(),
                        islands: islands.clone(),
                    }),
                    Connectivity::PlaneUnproven {
                        planes,
                        islands,
                        clearance,
                        min_width,
                        ..
                    } => out.push(Finding::Unassessed {
                        reason: format!(
                            "net '{net}' is connected only if the fill of {} joins it, and the \
                             modeled fill ({}, minimum width {}) leaves {} islands: {}",
                            planes.join(", "),
                            clearance.map_or_else(
                                || "no board clearance declared".to_owned(),
                                |c| format!("clearance {c}")
                            ),
                            min_width,
                            islands.len(),
                            islands
                                .iter()
                                .map(|island| island
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join(" "))
                                .collect::<Vec<_>>()
                                .join(" | ")
                        ),
                    }),
                    Connectivity::NoConnectionNeeded => out.push(Finding::Unassessed {
                        reason: format!(
                            "net '{net}' has fewer than two pins, so the link cannot be routed on it"
                        ),
                    }),
                    Connectivity::Connected => {
                        if let Some(budget) = &link.length_budget {
                            if route.routed_length > budget.max {
                                out.push(Finding::OverBudget {
                                    net: net.clone(),
                                    routed: route.routed_length,
                                    budget: budget.max,
                                });
                            }
                        }
                    }
                },
            }
        }
    }

    if digest_matches {
        for group in &job.matched_groups {
            let members: Vec<_> = job
                .links
                .iter()
                .filter(|l| l.matched_group.as_deref() == Some(group.id.as_str()))
                .collect();
            let mut lengths: Vec<(&NetRoute, Nm)> = Vec::new();
            let mut blocked: Vec<String> = Vec::new();
            for link in &members {
                for net in &link.nets {
                    match result.net(net) {
                        Some(route) if route.connectivity == Connectivity::Connected => {
                            lengths.push((route, route.routed_length));
                        }
                        Some(_) => blocked.push(format!("net '{net}' is not connected")),
                        None => blocked.push(format!("net '{net}' is absent")),
                    }
                }
            }
            let finding = if !blocked.is_empty() {
                Some(Finding::Unassessed {
                    reason: format!(
                        "skew in matched group '{}' not assessed: {}",
                        group.id,
                        blocked.join(", ")
                    ),
                })
            } else {
                let longest = lengths.iter().max_by_key(|(_, l)| *l);
                let shortest = lengths.iter().min_by_key(|(_, l)| *l);
                match (longest, shortest) {
                    (Some((long, lmax)), Some((short_net, lmin)))
                        if Nm(lmax.0 - lmin.0) > group.max_skew =>
                    {
                        Some(Finding::SkewExceeded {
                            group: group.id.clone(),
                            skew: Nm(lmax.0 - lmin.0),
                            max_skew: group.max_skew,
                            longest_net: long.net.clone(),
                            shortest_net: short_net.net.clone(),
                        })
                    }
                    _ => None,
                }
            };
            if let Some(finding) = finding {
                for link in &members {
                    findings
                        .entry(link.id.as_str())
                        .or_default()
                        .push(finding.clone());
                }
            }
        }
    }

    let mut summary = CheckSummary::default();
    let links: Vec<LinkCheck> = job
        .links
        .iter()
        .map(|link| {
            let found = findings.remove(link.id.as_str()).unwrap_or_default();
            let status = found
                .iter()
                .map(Finding::status)
                .max()
                .unwrap_or(LinkStatus::Passed);
            match status {
                LinkStatus::Passed => summary.passed += 1,
                LinkStatus::Failed => summary.failed += 1,
                LinkStatus::Unassessed => summary.unassessed += 1,
            }
            LinkCheck {
                link: link.id.clone(),
                status,
                findings: found,
            }
        })
        .collect();
    ModelCheck {
        format: CHECK_FORMAT.into(),
        job_board_sha256: job.board.sha256.clone(),
        result_board_sha256: result.board_sha256.clone(),
        links,
        summary,
        rules: result.rules.clone(),
    }
}

fn short(digest: &str) -> &str {
    &digest[..digest.len().min(12)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{
        Enforcement, FileIdentity, LengthBudget, LinkObligation, MatchedGroup, JOB_FORMAT,
        RESULT_FORMAT,
    };

    fn net(name: &str, length: u64, connected: bool) -> NetRoute {
        NetRoute {
            net: name.into(),
            connectivity: if connected {
                Connectivity::Connected
            } else {
                Connectivity::Open {
                    islands: vec![
                        vec![PinRef {
                            component: "U1".into(),
                            pin: "1".into(),
                        }],
                        vec![PinRef {
                            component: "U2".into(),
                            pin: "1".into(),
                        }],
                    ],
                    missing: 1,
                }
            },
            routed_length: Nm(length),
            segments: vec![],
            vias: vec![],
            pathway_segments: vec![],
            uses_plane: false,
        }
    }

    fn result(nets: Vec<NetRoute>) -> RouteResult {
        RouteResult {
            format: RESULT_FORMAT.into(),
            board_sha256: "abc".into(),
            nets,
            unsupported: vec![],
            unrouted: vec![],
            rules: RuleReport::default(),
            provenance: None,
        }
    }

    fn job(budget: u64) -> RouteJob {
        RouteJob {
            format: JOB_FORMAT.into(),
            board: FileIdentity {
                path: "b.dsn".into(),
                sha256: "abc".into(),
            },
            links: vec![
                LinkObligation {
                    id: "link0".into(),
                    nets: vec!["A".into()],
                    length_budget: Some(LengthBudget {
                        max: Nm(budget),
                        enforcement: Enforcement::Check,
                    }),
                    matched_group: None,
                    pathway_limits: vec![],
                },
                LinkObligation {
                    id: "usb".into(),
                    nets: vec!["D+".into(), "D-".into()],
                    length_budget: None,
                    matched_group: Some("pair".into()),
                    pathway_limits: vec![],
                },
            ],
            matched_groups: vec![MatchedGroup {
                id: "pair".into(),
                max_skew: Nm(100_000),
                enforcement: Enforcement::Check,
            }],
        }
    }

    #[test]
    fn budget_is_exact_at_the_nanometer() {
        // Stock 40.01 mm against a 40.02 mm route fails; 40.03 mm passes.
        let r = result(vec![
            net("A", 40_020_000, true),
            net("D+", 10_000_000, true),
            net("D-", 10_050_000, true),
        ]);
        let failing = check(&job(40_010_000), &r);
        assert_eq!(failing.links[0].status, LinkStatus::Failed);
        assert!(matches!(
            failing.links[0].findings[0],
            Finding::OverBudget {
                routed: Nm(40_020_000),
                budget: Nm(40_010_000),
                ..
            }
        ));
        let passing = check(&job(40_030_000), &r);
        assert_eq!(passing.links[0].status, LinkStatus::Passed);
        assert_eq!(passing.links[1].status, LinkStatus::Passed);
        assert!(passing.all_passed());
    }

    #[test]
    fn open_net_fails_and_blocks_skew() {
        let r = result(vec![
            net("A", 1, true),
            net("D+", 10_000_000, true),
            net("D-", 0, false),
        ]);
        let c = check(&job(10), &r);
        let usb = &c.links[1];
        assert_eq!(usb.status, LinkStatus::Failed);
        assert!(usb
            .findings
            .iter()
            .any(|f| matches!(f, Finding::Open { net, .. } if net == "D-")));
        assert!(usb.findings.iter().any(
            |f| matches!(f, Finding::Unassessed { reason } if reason.contains("not assessed"))
        ));
    }

    #[test]
    fn skew_beyond_limit_fails_every_member() {
        let r = result(vec![
            net("A", 1, true),
            net("D+", 10_000_000, true),
            net("D-", 10_100_001, true),
        ]);
        let c = check(&job(10), &r);
        assert!(matches!(
            &c.links[1].findings[0],
            Finding::SkewExceeded { skew: Nm(100_001), longest_net, .. } if longest_net == "D-"
        ));
    }

    #[test]
    fn missing_net_and_wrong_board_are_unassessed_never_passed() {
        let r = result(vec![net("D+", 1, true), net("D-", 1, true)]);
        let c = check(&job(10), &r);
        assert_eq!(c.links[0].status, LinkStatus::Unassessed);
        let mut other = result(vec![
            net("A", 1, true),
            net("D+", 1, true),
            net("D-", 1, true),
        ]);
        other.board_sha256 = "def".into();
        let c = check(&job(10), &other);
        assert!(c.links.iter().all(|l| l.status == LinkStatus::Unassessed));
        assert_eq!(c.summary.unassessed, 2);
        assert!(!c.all_passed());
    }
}
