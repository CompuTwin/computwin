//! Router contract: jobs, capabilities, results and provenance.
//!
//! A job states what the model requires. Each obligation says who enforces
//! it: the router while routing (`router`), or the harness afterwards
//! (`check`, the default). A job asking a router to enforce something it
//! cannot is rejected before the router runs; nothing is silently dropped.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::rules::RuleReport;
use crate::specctra::PinRef;
use crate::units::{Nm, Point};
use crate::RouteError;

pub const JOB_FORMAT: &str = "computwin.route-job.v1";
/// The result format. A plane that is not proven connected is reported as
/// `plane_unproven`; a plane's whole outline is never counted as copper.
pub const RESULT_FORMAT: &str = "computwin.route-result.v1";

/// A file identified by path and content digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileIdentity {
    pub path: String,
    pub sha256: String,
}

/// Who enforces an obligation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Enforcement {
    /// The harness checks the routed result. Every router supports this.
    #[default]
    Check,
    /// The router must honor it while routing.
    Router,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LengthBudget {
    /// Longest allowed routed length of each net of the link.
    pub max: Nm,
    #[serde(default)]
    pub enforcement: Enforcement,
}

/// A capacity limit the model declares on a pathway. A link that lists one
/// asks the router to keep its route within that limit while routing; the
/// harness cannot check it afterwards, so it is never `check` enforced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathwayLimit {
    FillRatio,
    SegmentLoad,
    BundleLoad,
}

impl PathwayLimit {
    pub fn label(self) -> &'static str {
        match self {
            PathwayLimit::FillRatio => "fill ratio",
            PathwayLimit::SegmentLoad => "segment load",
            PathwayLimit::BundleLoad => "bundle load",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkObligation {
    pub id: String,
    /// Board nets that realize the link. Every one must be routed.
    pub nets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_budget: Option<LengthBudget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_group: Option<String>,
    /// Pathway capacity limits the router must keep the route within.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pathway_limits: Vec<PathwayLimit>,
}

/// Nets of every member link must have routed lengths within `max_skew` of
/// each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchedGroup {
    pub id: String,
    pub max_skew: Nm,
    #[serde(default)]
    pub enforcement: Enforcement,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteJob {
    pub format: String,
    /// The board file given to the router (for Freerouting, the Specctra DSN).
    pub board: FileIdentity,
    pub links: Vec<LinkObligation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matched_groups: Vec<MatchedGroup>,
}

/// What a router can enforce while routing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouterCapabilities {
    pub router: String,
    pub connect_nets: bool,
    pub length_budget: bool,
    pub matched_length: bool,
    /// Keeps a route within each pathway's fill ratio limit.
    pub pathway_fill_ratio: bool,
    /// Keeps a route within each pathway segment's load limit.
    pub pathway_segment_load: bool,
    /// Keeps a route within each pathway segment's bundle load limit.
    pub pathway_bundle_load: bool,
}

impl RouterCapabilities {
    fn supports(&self, limit: PathwayLimit) -> bool {
        match limit {
            PathwayLimit::FillRatio => self.pathway_fill_ratio,
            PathwayLimit::SegmentLoad => self.pathway_segment_load,
            PathwayLimit::BundleLoad => self.pathway_bundle_load,
        }
    }
}

impl RouteJob {
    pub fn from_json(text: &str) -> Result<RouteJob, RouteError> {
        let job: RouteJob = serde_json::from_str(text)
            .map_err(|e| RouteError::InvalidJob(format!("cannot read route job: {e}")))?;
        job.validate_shape()?;
        Ok(job)
    }

    /// Structural checks that need neither a router nor a board.
    pub fn validate_shape(&self) -> Result<(), RouteError> {
        let mut problems = Vec::new();
        if self.format != JOB_FORMAT {
            problems.push(format!(
                "unsupported route job format: found {}, accepted {JOB_FORMAT}",
                self.format
            ));
        }
        let mut ids = BTreeSet::new();
        for link in &self.links {
            if !ids.insert(link.id.as_str()) {
                problems.push(format!("link '{}' appears more than once", link.id));
            }
            if link.nets.is_empty() {
                problems.push(format!("link '{}' names no nets", link.id));
            }
        }
        let mut groups = BTreeSet::new();
        for group in &self.matched_groups {
            if !groups.insert(group.id.as_str()) {
                problems.push(format!(
                    "matched group '{}' appears more than once",
                    group.id
                ));
            }
        }
        for link in &self.links {
            if let Some(group) = &link.matched_group {
                if !groups.contains(group.as_str()) {
                    problems.push(format!(
                        "link '{}' names undeclared matched group '{group}'",
                        link.id
                    ));
                }
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(RouteError::InvalidJob(problems.join("; ")))
        }
    }

    /// Reject the job before running if the router cannot enforce what it is
    /// asked to enforce. Every unsupported obligation is named.
    pub fn validate_for_router(&self, caps: &RouterCapabilities) -> Result<(), RouteError> {
        self.validate_shape()?;
        let mut problems = Vec::new();
        if !caps.connect_nets {
            problems.push(format!("router '{}' cannot connect nets", caps.router));
        }
        for link in &self.links {
            if let Some(budget) = &link.length_budget {
                if budget.enforcement == Enforcement::Router && !caps.length_budget {
                    problems.push(format!(
                        "link '{}' asks router '{}' to enforce a length budget of {}, which it cannot; use enforcement \"check\"",
                        link.id, caps.router, budget.max
                    ));
                }
            }
        }
        for link in &self.links {
            for limit in &link.pathway_limits {
                if !caps.supports(*limit) {
                    problems.push(format!(
                        "link '{}' asks router '{}' to keep its route within the pathway {} limit, which it cannot",
                        link.id,
                        caps.router,
                        limit.label()
                    ));
                }
            }
        }
        for group in &self.matched_groups {
            if group.enforcement == Enforcement::Router && !caps.matched_length {
                problems.push(format!(
                    "matched group '{}' asks router '{}' to enforce a skew of {}, which it cannot; use enforcement \"check\"",
                    group.id, caps.router, group.max_skew
                ));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(RouteError::InvalidJob(problems.join("; ")))
        }
    }

    /// Reject the job if it names nets the board does not have. `board_nets`
    /// is what the router's board offers (`Router::board_nets`).
    pub fn validate_nets(&self, board_nets: &BTreeSet<String>) -> Result<(), RouteError> {
        let missing: Vec<String> = self
            .links
            .iter()
            .flat_map(|link| {
                link.nets
                    .iter()
                    .filter(|net| !board_nets.contains(net.as_str()))
                    .map(move |net| format!("link '{}' net '{net}'", link.id))
            })
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(RouteError::InvalidJob(format!(
                "nets not on the board: {}",
                missing.join(", ")
            )))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutedSegment {
    pub layer: String,
    pub a: Point,
    pub b: Point,
    pub width: Nm,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutedVia {
    pub padstack: String,
    pub at: Point,
    pub layers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum Connectivity {
    /// Every pin of the net is joined by copper.
    Connected,
    /// The pins fall into more than one copper island. `missing` is the
    /// number of connections still needed (islands minus one).
    Open {
        islands: Vec<Vec<PinRef>>,
        missing: usize,
    },
    /// The net has fewer than two pins, so there is nothing to connect.
    NoConnectionNeeded,
    /// The pins are joined only if a plane's fill joins them, and the
    /// conservative fill model (other nets' copper grown by the clearance,
    /// necks narrower than `min_width` removed) does not. `islands` are the
    /// islands under that model.
    PlaneUnproven {
        planes: Vec<String>,
        islands: Vec<Vec<PinRef>>,
        missing: usize,
        clearance: Option<Nm>,
        min_width: Nm,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetRoute {
    pub net: String,
    pub connectivity: Connectivity,
    /// Total routed copper length of the net: each segment rounded up to the
    /// next nanometer, then summed. For a multi-pin net this is the length of
    /// the whole copper tree, not a pin-to-pin path. Via barrels are excluded
    /// because the stack-up is not known here.
    pub routed_length: Nm,
    pub segments: Vec<RoutedSegment>,
    pub vias: Vec<RoutedVia>,
    /// Ordered pathway segment identities of a cable route; empty for copper.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pathway_segments: Vec<String>,
    /// Whether a plane on this net was counted as copper.
    pub uses_plane: bool,
}

/// A net the router did not route, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unrouted {
    pub net: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub router: String,
    pub router_version: Option<String>,
    pub router_executable: Option<FileIdentity>,
    pub java: Option<FileIdentity>,
    pub java_version: Option<String>,
    pub settings: BTreeMap<String, String>,
    pub input: FileIdentity,
    pub output: Option<FileIdentity>,
    pub started_unix_ms: u64,
    pub finished_unix_ms: u64,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteResult {
    pub format: String,
    /// Digest of the board file the copper was routed on.
    pub board_sha256: String,
    pub nets: Vec<NetRoute>,
    /// Copper items or nets that could not be represented exactly.
    pub unsupported: Vec<String>,
    /// Nets the router declined to route, each with its reason. Empty for
    /// copper results, where an open net says everything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unrouted: Vec<Unrouted>,
    /// Track widths and clearances used, against the board's rules.
    pub rules: RuleReport,
    pub provenance: Option<Provenance>,
}

impl RouteResult {
    pub fn net(&self, name: &str) -> Option<&NetRoute> {
        self.nets.iter().find(|n| n.net == name)
    }

    /// Unrouted connections across all nets, comparable with Freerouting's
    /// "unrouted" count.
    pub fn missing_connections(&self) -> usize {
        self.nets
            .iter()
            .map(|n| match &n.connectivity {
                Connectivity::Open { missing, .. } => *missing,
                _ => 0,
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> RouteJob {
        RouteJob {
            format: JOB_FORMAT.into(),
            board: FileIdentity {
                path: "b.dsn".into(),
                sha256: "00".into(),
            },
            links: vec![LinkObligation {
                id: "usb".into(),
                nets: vec!["D+".into(), "D-".into()],
                length_budget: Some(LengthBudget {
                    max: Nm(40_010_000),
                    enforcement: Enforcement::Router,
                }),
                matched_group: Some("usb-pair".into()),
                pathway_limits: vec![],
            }],
            matched_groups: vec![MatchedGroup {
                id: "usb-pair".into(),
                max_skew: Nm(150_000),
                enforcement: Enforcement::Router,
            }],
        }
    }

    fn freerouting() -> RouterCapabilities {
        RouterCapabilities {
            router: "freerouting".into(),
            connect_nets: true,
            length_budget: false,
            matched_length: false,
            pathway_fill_ratio: false,
            pathway_segment_load: false,
            pathway_bundle_load: false,
        }
    }

    #[test]
    fn unsupported_router_obligations_are_rejected_by_name() {
        let err = job()
            .validate_for_router(&freerouting())
            .unwrap_err()
            .to_string();
        assert!(err.contains("link 'usb'"), "{err}");
        assert!(err.contains("40.01 mm"), "{err}");
        assert!(err.contains("matched group 'usb-pair'"), "{err}");
    }

    #[test]
    fn check_enforcement_is_accepted_by_any_router() {
        let mut job = job();
        job.links[0].length_budget.as_mut().unwrap().enforcement = Enforcement::Check;
        job.matched_groups[0].enforcement = Enforcement::Check;
        job.validate_for_router(&freerouting()).unwrap();
    }

    #[test]
    fn shape_errors_are_reported() {
        let mut job = job();
        job.format = "computwin.route-job.v2".into();
        job.links.push(job.links[0].clone());
        job.links[1].matched_group = Some("nope".into());
        let err = job.validate_shape().unwrap_err().to_string();
        assert!(
            err.contains(
                "unsupported route job format: found computwin.route-job.v2, \
                 accepted computwin.route-job.v1"
            ),
            "{err}"
        );
        assert!(err.contains("appears more than once"), "{err}");
        assert!(err.contains("undeclared matched group 'nope'"), "{err}");
    }

    #[test]
    fn unknown_job_fields_are_rejected() {
        let text = r#"{"format":"computwin.route-job.v1","board":{"path":"b","sha256":"0"},"links":[],"extra":1}"#;
        assert!(RouteJob::from_json(text).is_err());
        let ok = r#"{"format":"computwin.route-job.v1","board":{"path":"b","sha256":"0"},"links":[{"id":"l","nets":["N"],"length_budget":{"max":"40.01 mm"}}]}"#;
        let job = RouteJob::from_json(ok).unwrap();
        assert_eq!(
            job.links[0].length_budget.as_ref().unwrap().enforcement,
            Enforcement::Check
        );
    }
}
