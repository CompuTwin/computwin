//! RT-ARCH-796: the native pathway router is a `fabric_route::Router`. The
//! routing harness drives it through the same loop as Freerouting: job,
//! capabilities check, result, check against the model.

use fabric_engine::pathway_router::PathwayRouter;
use fabric_model::FabricDef;
use fabric_route::{
    run_harness, Connectivity, Enforcement, FileIdentity, HarnessOutcome, LengthBudget,
    LinkObligation, LinkStatus, MatchedGroup, Nm, PathwayLimit, RouteJob, Router, RouterSettings,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Two connectors of cable `cable` at (1,2,1) and (5,2,1) metres, a direct
/// 4 m run (`first`, `second` through `corner`) and a 6 m detour (`up`, `over`).
fn fabric(edit: impl FnOnce(&mut Value)) -> FabricDef {
    let mut value = serde_json::to_value(FabricDef::default()).unwrap();
    value["connectors"] = json!([
        {"id":"left","connector_type":"lc","authored_cable_id":"cable","position":{"x":1.0,"y":2.0,"z":1.0}},
        {"id":"right","connector_type":"lc","authored_cable_id":"cable","position":{"x":5.0,"y":2.0,"z":1.0}}
    ]);
    value["facility"] =
        json!({"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]});
    value["pathways"] = json!([{"id":"tray","name":"Tray","room":"room","segments":[
        {"id":"first","from":"left","to":"corner","polyline":[[1,2,1],[3,2,1]]},
        {"id":"second","from":"corner","to":"right","polyline":[[3,2,1],[5,2,1]]},
        {"id":"up","from":"left","to":"high","polyline":[[1,2,1],[1,3,1]]},
        {"id":"over","from":"high","to":"right","polyline":[[1,3,1],[5,3,1],[5,2,1]]}]}]);
    value["route_policies"] = json!([{"id":"shortest","objective":"shortest_valid"}]);
    edit(&mut value);
    serde_json::from_value(value).expect("fixture fabric")
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pathway-router-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The model snapshot the router reads as its board, and a job over it.
fn snapshot(dir: &Path, fabric: &FabricDef) -> (PathBuf, RouteJob) {
    let path = dir.join("model.json");
    std::fs::write(&path, serde_json::to_vec_pretty(fabric).unwrap()).unwrap();
    let sha256 = fabric_route::router::sha256_file(&path).unwrap();
    let job = RouteJob {
        format: fabric_route::contract::JOB_FORMAT.into(),
        board: FileIdentity {
            path: path.display().to_string(),
            sha256,
        },
        links: vec![LinkObligation {
            id: "cable".into(),
            nets: vec!["cable".into()],
            length_budget: Some(LengthBudget {
                max: Nm(4_000_000_000),
                enforcement: Enforcement::Check,
            }),
            matched_group: None,
            pathway_limits: vec![],
        }],
        matched_groups: vec![],
    };
    (path, job)
}

#[test]
fn the_pathway_router_is_a_router_and_the_harness_passes_its_shortest_route() {
    let dir = scratch("passes");
    let (board, job) = snapshot(&dir, &fabric(|_| {}));
    let router = PathwayRouter::new("shortest");
    assert_eq!(router.capabilities().router, "computwin-pathway");
    let report = run_harness(
        &router,
        &job,
        &board,
        &dir.join("out"),
        &[RouterSettings::default()],
    )
    .unwrap();
    assert!(
        matches!(report.outcome, HarnessOutcome::Passed { attempt: 0 }),
        "{:?}",
        report.attempts[0].error
    );
    let attempt = &report.attempts[0];
    let result = attempt.result.as_ref().unwrap();
    let net = result.net("cable").unwrap();
    assert_eq!(net.pathway_segments, ["first", "second"]);
    assert_eq!(net.routed_length, Nm(4_000_000_000));
    assert_eq!(net.connectivity, Connectivity::Connected);
    assert!(result.unrouted.is_empty());
    assert_eq!(
        attempt.check.as_ref().unwrap().links[0].status,
        LinkStatus::Passed
    );
    let provenance = attempt.provenance.clone();
    assert_eq!(provenance.router, "computwin-pathway");
    assert_eq!(
        provenance.router_version.as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(provenance.router_executable.is_none());
    assert_eq!(provenance.settings["policy"], "shortest");
    assert_eq!(provenance.input.sha256, job.board.sha256);
}

#[test]
fn a_budget_below_the_shortest_route_fails_the_check_and_the_design_is_unchanged() {
    let dir = scratch("budget");
    let (board, mut job) = snapshot(&dir, &fabric(|_| {}));
    job.links[0].length_budget.as_mut().unwrap().max = Nm(3_999_999_999);
    let before = std::fs::read(&board).unwrap();
    let report = run_harness(
        &PathwayRouter::new("shortest"),
        &job,
        &board,
        &dir.join("out"),
        &[RouterSettings::default()],
    )
    .unwrap();
    assert!(matches!(report.outcome, HarnessOutcome::NotPassed { .. }));
    assert_eq!(
        std::fs::read(&board).unwrap(),
        before,
        "the harness never changes the design"
    );
}

#[test]
fn a_job_with_an_obligation_the_router_cannot_enforce_is_rejected_before_it_runs() {
    let dir = scratch("rejected");
    let (board, mut job) = snapshot(&dir, &fabric(|_| {}));
    job.links[0].matched_group = Some("pair".into());
    job.matched_groups.push(MatchedGroup {
        id: "pair".into(),
        max_skew: Nm(1000),
        enforcement: Enforcement::Router,
    });
    let error = run_harness(
        &PathwayRouter::new("shortest"),
        &job,
        &board,
        &dir.join("out"),
        &[RouterSettings::default()],
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("matched group 'pair' asks router 'computwin-pathway' to enforce a skew of"),
        "{error}"
    );
    assert!(!dir.join("out").exists(), "nothing ran");
}

#[test]
fn a_cable_with_no_admissible_pathway_is_in_the_unrouted_list_with_its_reason() {
    let dir = scratch("unrouted");
    let blocked = fabric(|v| {
        v["pathways"][0]["segments"][0]["blocked"] = json!(true);
        v["pathways"][0]["segments"][2]["blocked"] = json!(true);
    });
    let (board, job) = snapshot(&dir, &blocked);
    let before = std::fs::read(&board).unwrap();
    let report = run_harness(
        &PathwayRouter::new("shortest"),
        &job,
        &board,
        &dir.join("out"),
        &[RouterSettings::default()],
    )
    .unwrap();
    let HarnessOutcome::NotPassed { links, .. } = &report.outcome else {
        panic!("{:?}", report.outcome)
    };
    assert_eq!(links, &["cable"]);
    let result = report.attempts[0].result.as_ref().unwrap();
    assert_eq!(result.unrouted.len(), 1);
    assert_eq!(result.unrouted[0].net, "cable");
    assert!(
        result.unrouted[0]
            .reason
            .contains("no valid pathway route joins the authored connector positions"),
        "{}",
        result.unrouted[0].reason
    );
    assert_eq!(std::fs::read(&board).unwrap(), before);
}

#[test]
fn a_job_asking_for_capacity_limits_is_rejected_before_it_runs_naming_each() {
    let dir = scratch("capacity");
    let (board, mut job) = snapshot(&dir, &fabric(|_| {}));
    job.links[0].pathway_limits = vec![
        PathwayLimit::FillRatio,
        PathwayLimit::SegmentLoad,
        PathwayLimit::BundleLoad,
    ];
    let error = run_harness(
        &PathwayRouter::new("shortest"),
        &job,
        &board,
        &dir.join("out"),
        &[RouterSettings::default()],
    )
    .unwrap_err()
    .to_string();
    for limit in ["fill ratio", "segment load", "bundle load"] {
        assert!(
            error.contains(&format!(
                "link 'cable' asks router 'computwin-pathway' to keep its route within the pathway {limit} limit, which it cannot"
            )),
            "{limit}: {error}"
        );
    }
    assert!(!dir.join("out").exists(), "nothing ran");
}

#[test]
fn a_cable_whose_shortest_route_exceeds_the_policy_maximum_is_unrouted_with_its_reason() {
    let dir = scratch("maximum");
    let tight = fabric(|v| v["route_policies"][0]["max_length_m"] = json!(3.5));
    let (board, job) = snapshot(&dir, &tight);
    let report = run_harness(
        &PathwayRouter::new("shortest"),
        &job,
        &board,
        &dir.join("out"),
        &[RouterSettings::default()],
    )
    .unwrap();
    let result = report.attempts[0].result.as_ref().unwrap();
    assert_eq!(result.unrouted.len(), 1);
    assert!(
        result.unrouted[0]
            .reason
            .contains("the shortest valid route of 4 m exceeds the policy maximum of 3.5 m"),
        "{}",
        result.unrouted[0].reason
    );
    assert!(matches!(report.outcome, HarnessOutcome::NotPassed { .. }));
}
