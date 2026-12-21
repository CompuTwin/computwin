//! CompuTwin's own pathway router behind the routing harness contract
//! (RT-ARCH-796).
//!
//! The search is `fabric_model::fixed_routes::shortest_valid_route`, the one
//! search: lowering calls it directly to select a `shortest_valid` route and
//! `assess` calls it to re-derive that route on reopen. This type exposes the
//! same search as a [`fabric_route::Router`], so facility cables run through
//! the same loop, result format and checks as board copper.
//!
//! The router's board is the model snapshot (a `FabricDef` as JSON): its
//! facility, pathways, route policies and authored connector positions. Its
//! links are cables, named by their authored cable id. It runs in-process, so
//! its provenance has no executable; its identity is its name, the version of
//! this crate and the digest of the snapshot it read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use fabric_model::fixed_routes::shortest_valid_route;
use fabric_model::physical::RouteObjective;
use fabric_model::FabricDef;
use fabric_route::router::{identity, sha256_bytes};
use fabric_route::specctra::PinRef;
use fabric_route::{
    Connectivity, FileIdentity, NetRoute, Nm, Provenance, RouteError, RouteResult, Router,
    RouterCapabilities, RouterRun, RouterSettings, Unrouted,
};
use serde::{Deserialize, Serialize};

/// The router's name in capabilities and provenance.
pub const ROUTER_NAME: &str = "computwin-pathway";
/// The format of the session file the router writes.
pub const SESSION_FORMAT: &str = "computwin.pathway-session.v1";

/// One cable's outcome in a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum CableOutcome {
    Routed {
        /// Ordered, directed pathway segment identities.
        pathway_segments: Vec<String>,
        /// Exact route length in nanometers.
        length_nm: u64,
    },
    Unrouted {
        reason: String,
    },
}

/// One cable of a session: its two connector ends and its outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CableSession {
    pub cable: String,
    pub ends: [String; 2],
    pub outcome: CableOutcome,
}

/// What a run of the router wrote: every authored cable, in id order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathwaySession {
    pub format: String,
    pub board_sha256: String,
    pub policy: String,
    pub cables: Vec<CableSession>,
}

/// The pathway router for one route policy of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathwayRouter {
    policy: String,
}

impl PathwayRouter {
    /// A router that selects routes under the route policy `policy`.
    pub fn new(policy: impl Into<String>) -> Self {
        Self {
            policy: policy.into(),
        }
    }
}

fn read_fabric(board: &Path) -> Result<FabricDef, RouteError> {
    read_fabric_hashed(board).map(|(fabric, _)| fabric)
}

/// The snapshot and the SHA-256 of the very bytes it was parsed from (one read).
fn read_fabric_hashed(board: &Path) -> Result<(FabricDef, String), RouteError> {
    let bytes =
        std::fs::read(board).map_err(|e| RouteError::Io(format!("{}: {e}", board.display())))?;
    let sha256 = sha256_bytes(&bytes);
    let fabric = serde_json::from_slice(&bytes).map_err(|e| {
        RouteError::InvalidJob(format!("{}: not a model snapshot: {e}", board.display()))
    })?;
    Ok((fabric, sha256))
}

/// Authored cables with exactly two ends, by cable id, with their end ids.
fn cables(fabric: &FabricDef) -> BTreeMap<String, Vec<String>> {
    let mut by_cable = BTreeMap::<String, Vec<String>>::new();
    for connector in &fabric.connectors {
        if let Some(cable) = &connector.authored_cable_id {
            by_cable
                .entry(cable.clone())
                .or_default()
                .push(connector.id.to_string());
        }
    }
    by_cable.retain(|_, ends| ends.len() == 2);
    by_cable
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Router for PathwayRouter {
    /// Connects cables. Length budgets and matched lengths are checked by the
    /// harness afterwards; capacity limits are not assessed at all, so a job
    /// that asks the router to keep within one is rejected.
    fn capabilities(&self) -> RouterCapabilities {
        RouterCapabilities {
            router: ROUTER_NAME.into(),
            connect_nets: true,
            length_budget: false,
            matched_length: false,
            pathway_fill_ratio: false,
            pathway_segment_load: false,
            pathway_bundle_load: false,
        }
    }

    fn board_nets(&self, board: &Path) -> Result<BTreeSet<String>, RouteError> {
        Ok(cables(&read_fabric(board)?).into_keys().collect())
    }

    fn route(
        &self,
        board: &Path,
        session_out: &Path,
        settings: &RouterSettings,
    ) -> Result<RouterRun, RouteError> {
        settings.validate()?;
        if let Some(key) = settings.0.keys().next() {
            return Err(RouteError::InvalidJob(format!(
                "the pathway router has no setting '{key}'; the route policy is the router's configuration"
            )));
        }
        let (fabric, input_sha256) = read_fabric_hashed(board)?;
        let policy = fabric
            .route_policies
            .iter()
            .find(|p| p.id == self.policy)
            .ok_or_else(|| RouteError::Router(format!("unknown route policy {}", self.policy)))?;
        if policy.objective != RouteObjective::ShortestValid {
            return Err(RouteError::Unsupported(format!(
                "route policy {} has objective {:?}; the pathway router implements shortest_valid only",
                policy.id, policy.objective
            )));
        }
        let input = FileIdentity {
            path: board.display().to_string(),
            sha256: input_sha256,
        };
        let started_unix_ms = unix_ms();
        let mut routed = Vec::new();
        for (cable, ends) in cables(&fabric) {
            let outcome = match shortest_valid_route(&fabric, &cable, &self.policy)
                .map_err(|e| RouteError::Router(e.to_string()))?
            {
                None => CableOutcome::Unrouted {
                    reason: "no valid pathway route joins the authored connector positions".into(),
                },
                Some((_, length)) if policy.max_length_m.is_some_and(|m| length.meters() > m) => {
                    CableOutcome::Unrouted {
                        reason: format!(
                            "the shortest valid route of {length} exceeds the policy maximum of {} m",
                            policy.max_length_m.unwrap_or_default()
                        ),
                    }
                }
                Some((pathway_segments, length)) => CableOutcome::Routed {
                    pathway_segments,
                    length_nm: length.nm(),
                },
            };
            routed.push(CableSession {
                cable,
                ends: [ends[0].clone(), ends[1].clone()],
                outcome,
            });
        }
        let session = PathwaySession {
            format: SESSION_FORMAT.into(),
            board_sha256: input.sha256.clone(),
            policy: self.policy.clone(),
            cables: routed,
        };
        let bytes = serde_json::to_vec_pretty(&session)
            .map_err(|e| RouteError::Io(format!("cannot write the session: {e}")))?;
        std::fs::write(session_out, bytes)
            .map_err(|e| RouteError::Io(format!("{}: {e}", session_out.display())))?;
        let output = identity(session_out)?;
        let finished_unix_ms = unix_ms();
        Ok(RouterRun {
            provenance: Provenance {
                router: ROUTER_NAME.into(),
                router_version: Some(env!("CARGO_PKG_VERSION").into()),
                router_executable: None,
                java: None,
                java_version: None,
                settings: BTreeMap::from([("policy".to_owned(), self.policy.clone())]),
                input,
                output: Some(output),
                started_unix_ms,
                finished_unix_ms,
                exit_code: Some(0),
                timed_out: false,
            },
            session: Some(session_out.to_path_buf()),
            stdout_log: Default::default(),
            stderr_log: Default::default(),
        })
    }

    fn read_result(
        &self,
        _board: &Path,
        board_sha256: &str,
        session: &Path,
    ) -> Result<RouteResult, RouteError> {
        let text = std::fs::read_to_string(session)
            .map_err(|e| RouteError::Io(format!("{}: {e}", session.display())))?;
        let session: PathwaySession = serde_json::from_str(&text)
            .map_err(|e| RouteError::Parse(format!("pathway session: {e}")))?;
        if session.format != SESSION_FORMAT {
            return Err(RouteError::Parse(format!(
                "unsupported pathway session format: found {}, accepted {SESSION_FORMAT}",
                session.format
            )));
        }
        if session.board_sha256 != board_sha256 {
            return Err(RouteError::InvalidJob(format!(
                "the session was routed on snapshot {}, not {board_sha256}",
                session.board_sha256
            )));
        }
        let mut nets = Vec::new();
        let mut unrouted = Vec::new();
        for cable in session.cables {
            match cable.outcome {
                CableOutcome::Routed {
                    pathway_segments,
                    length_nm,
                } => nets.push(NetRoute {
                    net: cable.cable,
                    connectivity: Connectivity::Connected,
                    routed_length: Nm(length_nm),
                    segments: Vec::new(),
                    vias: Vec::new(),
                    pathway_segments,
                    uses_plane: false,
                }),
                CableOutcome::Unrouted { reason } => {
                    let end = |connector: &String| {
                        vec![PinRef {
                            component: connector.clone(),
                            pin: cable.cable.clone(),
                        }]
                    };
                    nets.push(NetRoute {
                        net: cable.cable.clone(),
                        connectivity: Connectivity::Open {
                            islands: vec![end(&cable.ends[0]), end(&cable.ends[1])],
                            missing: 1,
                        },
                        routed_length: Nm(0),
                        segments: Vec::new(),
                        vias: Vec::new(),
                        pathway_segments: Vec::new(),
                        uses_plane: false,
                    });
                    unrouted.push(Unrouted {
                        net: cable.cable,
                        reason,
                    });
                }
            }
        }
        Ok(RouteResult {
            format: fabric_route::contract::RESULT_FORMAT.into(),
            board_sha256: board_sha256.into(),
            nets,
            unsupported: Vec::new(),
            unrouted,
            rules: Default::default(),
            provenance: None,
        })
    }
}
