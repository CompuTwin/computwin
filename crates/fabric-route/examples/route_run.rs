//! Run the harness with a user-installed Freerouting:
//! `cargo run -p fabric-route --example route_run -- board.dsn freerouting.jar out_dir max_passes [timeout_s] [net ...]`
//! Without nets, every net with two or more pins becomes one link.
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use fabric_route::{
    contract::JOB_FORMAT, parse_dsn, router::sha256_file, run_harness, FileIdentity, Freerouting,
    HarnessOutcome, LinkObligation, RouteJob, RouterSettings,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        eprintln!(
            "usage: route_run board.dsn freerouting.jar out_dir max_passes [timeout_s] [net ...]"
        );
        return ExitCode::from(2);
    }
    let board = PathBuf::from(&args[0]);
    let timeout = args.get(4).and_then(|t| t.parse().ok()).unwrap_or(600u64);
    let dsn = parse_dsn(&std::fs::read_to_string(&board).unwrap()).unwrap();
    let nets: Vec<String> = if args.len() > 5 {
        args[5..].to_vec()
    } else {
        dsn.nets
            .iter()
            .filter(|(_, p)| p.len() >= 2)
            .map(|(n, _)| n.clone())
            .collect()
    };
    let job = RouteJob {
        format: JOB_FORMAT.into(),
        board: FileIdentity {
            path: args[0].clone(),
            sha256: sha256_file(&board).unwrap(),
        },
        links: nets
            .iter()
            .map(|n| LinkObligation {
                id: n.clone(),
                nets: vec![n.clone()],
                length_budget: None,
                matched_group: None,
                pathway_limits: vec![],
            })
            .collect(),
        matched_groups: vec![],
    };
    let router = Freerouting {
        java: "java".into(),
        jar: PathBuf::from(&args[1]),
        java_options: vec!["-Xmx4g".into()],
        timeout: Duration::from_secs(timeout),
    };
    let mut settings = RouterSettings::default();
    settings
        .0
        .insert("router.autorouter.max_passes".into(), args[3].clone());
    settings
        .0
        .insert("router.optimizer.enabled".into(), "false".into());
    if let Ok(passes) = std::env::var("FANOUT_PASSES") {
        settings.0.insert("router.fanout.max_passes".into(), passes);
    }
    match run_harness(&router, &job, &board, &PathBuf::from(&args[2]), &[settings]) {
        Ok(report) => {
            for a in &report.attempts {
                let p = &a.provenance;
                println!(
                    "attempt {} version={:?} exit={:?} timed_out={} seconds={} error={:?}",
                    a.index,
                    p.router_version,
                    p.exit_code,
                    p.timed_out,
                    (p.finished_unix_ms - p.started_unix_ms) / 1000,
                    a.error
                );
                if let (Some(r), Some(c)) = (&a.result, &a.check) {
                    println!("  missing_connections={} links passed={} failed={} unassessed={} unsupported={:?}", r.missing_connections(), c.summary.passed, c.summary.failed, c.summary.unassessed, r.unsupported);
                }
            }
            match &report.outcome {
                HarnessOutcome::Passed { attempt } => {
                    println!("outcome: passed on attempt {attempt}")
                }
                HarnessOutcome::NotPassed { reason, links } => {
                    println!("outcome: {reason}; {} link(s) not passing", links.len())
                }
            }
            std::fs::write(
                PathBuf::from(&args[2]).join("report.json"),
                serde_json::to_vec_pretty(&report).unwrap(),
            )
            .unwrap();
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
