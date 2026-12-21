//! The routing loop: run the router, read its session, check against the
//! job, and retry with other router settings while attempts remain.
//!
//! The harness changes router settings only, never the design. It verifies
//! the board file's digest before every attempt, compares the router's own
//! record of its input after it, and reads the board once more only through
//! a digest check; a board that changed stops the run with an error. When no attempt passes, it stops and reports every
//! attempt with its per-link findings; a person or agent decides what to
//! change in the design.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::check::{check, LinkStatus, ModelCheck};
use crate::contract::{Provenance, RouteJob, RouteResult};
use crate::router::{board_changed, sha256_file, Router, RouterSettings};
use crate::RouteError;

pub const HARNESS_FORMAT: &str = "computwin.route-harness.v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessAttempt {
    pub index: usize,
    pub settings: RouterSettings,
    pub provenance: Provenance,
    pub result: Option<RouteResult>,
    pub check: Option<ModelCheck>,
    /// Why this attempt produced no checkable result, if it did not.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum HarnessOutcome {
    Passed {
        attempt: usize,
    },
    /// No attempt passed within the design. `links` lists each link that
    /// did not pass in the last checked attempt.
    NotPassed {
        reason: String,
        links: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessReport {
    pub format: String,
    pub board_sha256: String,
    pub attempts: Vec<HarnessAttempt>,
    pub outcome: HarnessOutcome,
}

/// Run `router` on `board` for `job`, trying each settings entry in order
/// until one passes. Session files and logs are written into `out_dir`.
/// The router reads its own board and session (`Router::board_nets`,
/// `Router::read_result`); the loop, the digest binding and the check are the
/// same for every router.
pub fn run_harness(
    router: &dyn Router,
    job: &RouteJob,
    board: &Path,
    out_dir: &Path,
    attempts: &[RouterSettings],
) -> Result<HarnessReport, RouteError> {
    if attempts.is_empty() {
        return Err(RouteError::InvalidJob(
            "at least one router settings attempt is required".into(),
        ));
    }
    for settings in attempts {
        settings.validate()?;
    }
    let board_sha256 = sha256_file(board)?;
    if board_sha256 != job.board.sha256 {
        return Err(RouteError::InvalidJob(format!(
            "board {} has digest {board_sha256}, but the job names {}",
            board.display(),
            job.board.sha256
        )));
    }
    job.validate_for_router(&router.capabilities())?;
    job.validate_nets(&router.board_nets(board)?)?;
    std::fs::create_dir_all(out_dir)
        .map_err(|e| RouteError::Io(format!("{}: {e}", out_dir.display())))?;

    let mut records = Vec::new();
    for (index, settings) in attempts.iter().enumerate() {
        let now = sha256_file(board)?;
        if now != board_sha256 {
            return Err(board_changed(board, &now));
        }
        let session_out = out_dir.join(format!("attempt-{index}.ses"));
        let run = router.route(board, &session_out, settings)?;
        // The router's own record of the bytes it read must be the job's.
        if run.provenance.input.sha256 != board_sha256 {
            return Err(board_changed(board, &run.provenance.input.sha256));
        }
        let mut record = HarnessAttempt {
            index,
            settings: settings.clone(),
            provenance: run.provenance.clone(),
            result: None,
            check: None,
            error: None,
        };
        match &run.session {
            None => {
                record.error = Some(if run.provenance.timed_out {
                    "router timed out before writing a session".into()
                } else {
                    format!(
                        "router exited with {:?} and wrote no session; see {}",
                        run.provenance.exit_code,
                        run.stderr_log.display()
                    )
                });
            }
            Some(session) => match router.read_result(board, &board_sha256, session) {
                Ok(mut result) => {
                    result.provenance = Some(run.provenance.clone());
                    record.check = Some(check(job, &result));
                    record.result = Some(result);
                }
                // A board that moved is not a session that cannot be read.
                Err(e @ RouteError::BoardChanged(_)) => return Err(e),
                Err(e) => record.error = Some(e.to_string()),
            },
        }
        let passed = record.check.as_ref().is_some_and(ModelCheck::all_passed);
        records.push(record);
        if passed {
            return Ok(HarnessReport {
                format: HARNESS_FORMAT.into(),
                board_sha256,
                attempts: records,
                outcome: HarnessOutcome::Passed { attempt: index },
            });
        }
    }
    let links = records
        .iter()
        .rev()
        .find_map(|r| r.check.as_ref())
        .map(|c| {
            c.links
                .iter()
                .filter(|l| l.status != LinkStatus::Passed)
                .map(|l| l.link.clone())
                .collect()
        })
        // No attempt produced a checkable result: no link passed.
        .unwrap_or_else(|| job.links.iter().map(|l| l.id.clone()).collect());
    Ok(HarnessReport {
        format: HARNESS_FORMAT.into(),
        board_sha256,
        attempts: records,
        outcome: HarnessOutcome::NotPassed {
            reason: format!(
                "routing did not pass within the design after {} attempt(s); the design is unchanged",
                attempts.len()
            ),
            links,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{FileIdentity, LinkObligation, RouterCapabilities, JOB_FORMAT};
    use crate::router::RouterRun;
    use crate::specctra::tests::SMALL_DSN;
    use std::cell::Cell;
    use std::path::PathBuf;

    /// Writes a session that routes SIG only from the second attempt on.
    struct FakeRouter {
        calls: Cell<usize>,
    }

    const ROUTED: &str = r#"(session t (routes (resolution um 10)
  (network_out (net SIG (wire (path F.Cu 2000  15000 -10000  50000 -10000  50000 -15000))))))"#;
    const UNROUTED: &str = "(session t (routes (resolution um 10) (network_out)))";

    impl Router for FakeRouter {
        fn capabilities(&self) -> RouterCapabilities {
            RouterCapabilities {
                router: "fake".into(),
                connect_nets: true,
                length_budget: false,
                matched_length: false,
                pathway_fill_ratio: false,
                pathway_segment_load: false,
                pathway_bundle_load: false,
            }
        }

        fn board_nets(
            &self,
            board: &Path,
        ) -> Result<std::collections::BTreeSet<String>, RouteError> {
            crate::router::specctra_board_nets(board)
        }

        fn read_result(
            &self,
            board: &Path,
            board_sha256: &str,
            session: &Path,
        ) -> Result<crate::contract::RouteResult, RouteError> {
            crate::router::specctra_result(board, board_sha256, session)
        }

        fn route(
            &self,
            board: &Path,
            out: &Path,
            settings: &RouterSettings,
        ) -> Result<RouterRun, RouteError> {
            let call = self.calls.get();
            self.calls.set(call + 1);
            std::fs::write(out, if call == 0 { UNROUTED } else { ROUTED }).unwrap();
            Ok(RouterRun {
                provenance: Provenance {
                    router: "fake".into(),
                    router_version: None,
                    router_executable: None,
                    java: None,
                    java_version: None,
                    settings: settings.0.clone(),
                    input: crate::router::identity(board)?,
                    output: Some(crate::router::identity(out)?),
                    started_unix_ms: 0,
                    finished_unix_ms: 0,
                    exit_code: Some(0),
                    timed_out: false,
                },
                session: Some(out.to_path_buf()),
                stdout_log: PathBuf::new(),
                stderr_log: PathBuf::new(),
            })
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fabric-route-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn board_without_wiring(dir: &Path) -> (PathBuf, String) {
        let text = SMALL_DSN.replace(
            "(wire (path F.Cu 200  1500 -1000  5000 -1000  5000 -1500)(net SIG)(type normal))",
            "",
        );
        let path = dir.join("board.dsn");
        std::fs::write(&path, text).unwrap();
        let sha = sha256_file(&path).unwrap();
        (path, sha)
    }

    fn job(sha: &str) -> RouteJob {
        RouteJob {
            format: JOB_FORMAT.into(),
            board: FileIdentity {
                path: "board.dsn".into(),
                sha256: sha.into(),
            },
            links: vec![LinkObligation {
                id: "sig".into(),
                nets: vec!["SIG".into()],
                length_budget: None,
                matched_group: None,
                pathway_limits: vec![],
            }],
            matched_groups: vec![],
        }
    }

    fn passes(n: &str) -> RouterSettings {
        let mut s = RouterSettings::default();
        s.0.insert("router.autorouter.max_passes".into(), n.into());
        s
    }

    #[test]
    fn retries_with_router_settings_until_a_pass_and_keeps_every_attempt() {
        let dir = scratch("retry");
        let (board, sha) = board_without_wiring(&dir);
        let router = FakeRouter {
            calls: Cell::new(0),
        };
        let report = run_harness(
            &router,
            &job(&sha),
            &board,
            &dir.join("out"),
            &[passes("1"), passes("4")],
        )
        .unwrap();
        assert_eq!(report.outcome, HarnessOutcome::Passed { attempt: 1 });
        assert_eq!(report.attempts.len(), 2);
        assert_eq!(report.attempts[0].check.as_ref().unwrap().summary.failed, 1);
        assert_eq!(report.attempts[1].settings, passes("4"));
        // The board is untouched.
        assert_eq!(sha256_file(&board).unwrap(), sha);
    }

    /// RT-ARCH-796: the pathway fields added to the result are absent from a
    /// copper result, so a Specctra router's result file keeps its bytes.
    #[test]
    fn a_copper_result_serializes_without_the_pathway_fields() {
        let dir = scratch("bytes");
        let (board, sha) = board_without_wiring(&dir);
        let router = FakeRouter {
            calls: Cell::new(1),
        };
        let report = run_harness(
            &router,
            &job(&sha),
            &board,
            &dir.join("out"),
            &[passes("1")],
        )
        .unwrap();
        let result = report.attempts[0].result.as_ref().unwrap();
        let text = serde_json::to_string(result).unwrap();
        assert!(!text.contains("pathway_segments"), "{text}");
        assert!(!text.contains("unrouted"), "{text}");
        assert!(text.contains("\"unsupported\""), "{text}");
    }

    #[test]
    fn stops_and_reports_when_no_attempt_passes() {
        let dir = scratch("stop");
        let (board, sha) = board_without_wiring(&dir);
        let router = FakeRouter {
            calls: Cell::new(0),
        };
        let report = run_harness(
            &router,
            &job(&sha),
            &board,
            &dir.join("out"),
            &[passes("1")],
        )
        .unwrap();
        match report.outcome {
            HarnessOutcome::NotPassed { links, reason } => {
                assert_eq!(links, ["sig"]);
                assert!(reason.contains("design is unchanged"));
            }
            other => panic!("expected not passed, got {other:?}"),
        }
    }

    /// Writes a passing session like `FakeRouter`, then rewrites the board
    /// file before it returns: a designer re-exporting the board while the
    /// router runs.
    struct RewritingRouter {
        replacement: String,
    }

    impl Router for RewritingRouter {
        fn capabilities(&self) -> RouterCapabilities {
            FakeRouter {
                calls: Cell::new(0),
            }
            .capabilities()
        }

        fn board_nets(
            &self,
            board: &Path,
        ) -> Result<std::collections::BTreeSet<String>, RouteError> {
            crate::router::specctra_board_nets(board)
        }

        fn read_result(
            &self,
            board: &Path,
            board_sha256: &str,
            session: &Path,
        ) -> Result<crate::contract::RouteResult, RouteError> {
            crate::router::specctra_result(board, board_sha256, session)
        }

        fn route(
            &self,
            board: &Path,
            out: &Path,
            settings: &RouterSettings,
        ) -> Result<RouterRun, RouteError> {
            let fake = FakeRouter {
                calls: Cell::new(1),
            };
            let run = fake.route(board, out, settings)?;
            std::fs::write(board, &self.replacement).unwrap();
            Ok(run)
        }
    }

    fn assert_changed_error(err: &RouteError, board: &Path) {
        let text = err.to_string();
        assert!(
            text.contains("changed during the run") && text.contains(&board.display().to_string()),
            "{text}"
        );
        assert!(!text.contains("did not pass"), "{text}");
    }

    #[test]
    fn a_board_rewritten_while_the_router_runs_stops_the_run_even_if_the_new_board_passes() {
        let dir = scratch("rewrite-pass");
        let (board, sha) = board_without_wiring(&dir);
        let original = std::fs::read_to_string(&board).unwrap();
        // The same board with a trailing newline: the session still passes.
        let router = RewritingRouter {
            replacement: format!("{original}\n"),
        };
        let err = run_harness(
            &router,
            &job(&sha),
            &board,
            &dir.join("out"),
            &[passes("1")],
        )
        .unwrap_err();
        assert_changed_error(&err, &board);
    }

    #[test]
    fn a_board_rewritten_so_the_check_would_fail_reports_the_change_not_a_routing_failure() {
        let dir = scratch("rewrite-fail");
        let (board, sha) = board_without_wiring(&dir);
        let original = std::fs::read_to_string(&board).unwrap();
        // R2 moved away from the session's copper: the check would fail.
        let moved = original.replace(
            "(place R2 5000 -1000 front 90)",
            "(place R2 9000 -9000 front 90)",
        );
        assert_ne!(moved, original);
        let router = RewritingRouter { replacement: moved };
        let err = run_harness(
            &router,
            &job(&sha),
            &board,
            &dir.join("out"),
            &[passes("1")],
        )
        .unwrap_err();
        assert_changed_error(&err, &board);
    }

    /// Routes like `FakeRouter` but records another digest as the bytes it read.
    struct MisreadingRouter;

    impl Router for MisreadingRouter {
        fn capabilities(&self) -> RouterCapabilities {
            RewritingRouter {
                replacement: String::new(),
            }
            .capabilities()
        }

        fn board_nets(
            &self,
            board: &Path,
        ) -> Result<std::collections::BTreeSet<String>, RouteError> {
            crate::router::specctra_board_nets(board)
        }

        fn read_result(
            &self,
            board: &Path,
            board_sha256: &str,
            session: &Path,
        ) -> Result<crate::contract::RouteResult, RouteError> {
            crate::router::specctra_result(board, board_sha256, session)
        }

        fn route(
            &self,
            board: &Path,
            out: &Path,
            settings: &RouterSettings,
        ) -> Result<RouterRun, RouteError> {
            let mut run = FakeRouter {
                calls: Cell::new(1),
            }
            .route(board, out, settings)?;
            run.provenance.input.sha256 = "1111".into();
            Ok(run)
        }
    }

    #[test]
    fn a_run_that_records_another_input_digest_stops_the_run() {
        let dir = scratch("misread");
        let (board, sha) = board_without_wiring(&dir);
        let err = run_harness(
            &MisreadingRouter,
            &job(&sha),
            &board,
            &dir.join("out"),
            &[passes("1")],
        )
        .unwrap_err();
        assert_changed_error(&err, &board);
    }

    /// Times out without writing a session.
    struct SilentRouter;

    impl Router for SilentRouter {
        fn capabilities(&self) -> RouterCapabilities {
            FakeRouter {
                calls: Cell::new(0),
            }
            .capabilities()
        }

        fn board_nets(
            &self,
            board: &Path,
        ) -> Result<std::collections::BTreeSet<String>, RouteError> {
            crate::router::specctra_board_nets(board)
        }

        fn read_result(
            &self,
            board: &Path,
            board_sha256: &str,
            session: &Path,
        ) -> Result<crate::contract::RouteResult, RouteError> {
            crate::router::specctra_result(board, board_sha256, session)
        }

        fn route(
            &self,
            board: &Path,
            _out: &Path,
            settings: &RouterSettings,
        ) -> Result<RouterRun, RouteError> {
            Ok(RouterRun {
                provenance: Provenance {
                    router: "silent".into(),
                    router_version: None,
                    router_executable: None,
                    java: None,
                    java_version: None,
                    settings: settings.0.clone(),
                    input: crate::router::identity(board)?,
                    output: None,
                    started_unix_ms: 0,
                    finished_unix_ms: 0,
                    exit_code: None,
                    timed_out: true,
                },
                session: None,
                stdout_log: PathBuf::new(),
                stderr_log: PathBuf::new(),
            })
        }
    }

    #[test]
    fn a_run_without_a_session_leaves_every_link_not_passed() {
        let dir = scratch("silent");
        let (board, sha) = board_without_wiring(&dir);
        let report = run_harness(
            &SilentRouter,
            &job(&sha),
            &board,
            &dir.join("out"),
            &[passes("1")],
        )
        .unwrap();
        assert_eq!(
            report.attempts[0].error.as_deref(),
            Some("router timed out before writing a session")
        );
        match report.outcome {
            HarnessOutcome::NotPassed { links, .. } => assert_eq!(links, ["sig"]),
            other => panic!("expected not passed, got {other:?}"),
        }
    }

    #[test]
    fn rejects_a_board_that_differs_from_the_job() {
        let dir = scratch("digest");
        let (board, _) = board_without_wiring(&dir);
        let router = FakeRouter {
            calls: Cell::new(0),
        };
        let err = run_harness(
            &router,
            &job("0000"),
            &board,
            &dir.join("out"),
            &[passes("1")],
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("but the job names 0000"), "{err}");
        assert_eq!(router.calls.get(), 0);
    }

    #[test]
    fn rejects_jobs_naming_nets_not_on_the_board_before_running() {
        let dir = scratch("nets");
        let (board, sha) = board_without_wiring(&dir);
        let mut job = job(&sha);
        job.links[0].nets.push("NOPE".into());
        let router = FakeRouter {
            calls: Cell::new(0),
        };
        let err = run_harness(&router, &job, &board, &dir.join("out"), &[passes("1")])
            .unwrap_err()
            .to_string();
        assert!(err.contains("net 'NOPE'"), "{err}");
        assert_eq!(router.calls.get(), 0);
    }
}
