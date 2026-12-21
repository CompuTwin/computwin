//! RT-ARCH-054: chaos engine surfaces outside `fabric_chaos::run` obey the run
//! contract. Every reconciliation snapshot states its window and domain, and
//! an engine runs only from the explicit seed it records.

use fabric_chaos::config::{ChaosConfig, TechnicianConfig};
use fabric_chaos::engine::ChaosEngine;
use fabric_chaos::stats::{RunDomain, TickWindow};
use fabric_model::FabricDef;

use crate::support;

fn fixture() -> FabricDef {
    support::native_fabric("onboarding-leaf-spine")
}

fn active() -> ChaosConfig {
    ChaosConfig {
        event_probability: 0.5,
        ..Default::default()
    }
}

fn stream(fabric: &FabricDef, seed: u64) -> Vec<String> {
    let mut engine =
        ChaosEngine::new(fabric.clone(), active(), TechnicianConfig::default(), seed).unwrap();
    (0..50)
        .map(|_| serde_json::to_string(&engine.tick().chaos_events).unwrap())
        .collect()
}

#[test]
fn every_recon_snapshot_states_its_tick_window_and_domain() {
    let fabric = fixture();
    let domain = RunDomain::of(&fabric);
    let mut engine =
        ChaosEngine::new(fabric.clone(), active(), TechnicianConfig::default(), 5).unwrap();
    assert_eq!(engine.domain(), &domain);
    for _ in 0..40 {
        let result = engine.tick();
        let snapshot = result.snapshot.expect("every tick closes with a snapshot");
        assert_eq!(
            snapshot.window,
            TickWindow {
                start: result.tick,
                stop: result.tick + 1
            }
        );
        assert_eq!(snapshot.domain, domain);
        assert_eq!(snapshot.total_desired, domain.desired_links);
    }
    for (index, snapshot) in engine.stats_history.all().iter().enumerate() {
        assert_eq!(snapshot.window.start, index as u64 + 1);
        assert_eq!(snapshot.domain, domain);
    }
}

#[test]
fn engine_records_and_uses_its_explicit_seed() {
    let fabric = fixture();
    for seed in [3u64, 4] {
        let engine =
            ChaosEngine::new(fabric.clone(), active(), TechnicianConfig::default(), seed).unwrap();
        assert_eq!(engine.seed(), seed);
    }
    let reference = stream(&fabric, 7);
    assert!(reference.iter().any(|tick| tick != "[]"));
    assert_eq!(
        stream(&fabric, 7),
        reference,
        "a seed reproduces its stream"
    );
    let distinct: std::collections::BTreeSet<_> =
        (0..8).map(|seed| stream(&fabric, seed)).collect();
    assert!(
        distinct.len() > 1,
        "the stream must depend on the explicit seed"
    );
}

/// RT-ARCH-772: the reconcile behind every snapshot covers the same desired
/// connections as the run domain, copper links included.
#[test]
fn snapshot_counts_cover_the_run_domain() {
    let fabric = support::fixture_fabric(support::C04);
    let copper = fabric
        .connections
        .iter()
        .filter(|connection| connection.medium == fabric_model::CableMedium::Copper)
        .count();
    assert_eq!((copper, fabric.connections.len()), (64, 128));
    let domain = RunDomain::of(&fabric);
    assert_eq!(domain.desired_links, 128);
    let quiet = ChaosConfig {
        event_probability: 0.0,
        ..Default::default()
    };
    let mut engine = ChaosEngine::new(fabric, quiet, TechnicianConfig::default(), 1).unwrap();
    for _ in 0..20 {
        let snapshot = engine.tick().snapshot.expect("snapshot");
        assert_eq!(snapshot.total_desired, domain.desired_links);
        assert_eq!(snapshot.matched, 128);
    }
}

/// RT-ARCH-756: a chaos run is a function of design, config and seed. Two
/// engines built apart in wall-clock time produce identical observed
/// topology, tickets, timeline and history: no state reads the wall clock.
#[test]
fn same_seed_runs_produce_identical_state() {
    let fabric = fixture();
    let config = ChaosConfig {
        event_probability: 0.5,
        weight_degradation: 30,
        ..Default::default()
    };
    let technician = TechnicianConfig {
        travel_ticks: 2,
        repair_ticks: 2,
        ..Default::default()
    };
    let state = |engine: &ChaosEngine| {
        serde_json::to_string(&(
            engine.observed(),
            &engine.tickets,
            &engine.timeline,
            &engine.stats_history,
        ))
        .unwrap()
    };
    let mut first =
        ChaosEngine::new(fabric.clone(), config.clone(), technician.clone(), 21).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let mut second = ChaosEngine::new(fabric, config, technician, 21).unwrap();
    let mut repairs = 0;
    for _ in 0..300 {
        let a = first.tick();
        second.tick();
        repairs += a
            .technician_events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    fabric_chaos::technician::TechnicianEvent::RepairCompleted { .. }
                )
            })
            .count();
    }
    assert!(repairs > 0, "the run must exercise repairs");
    assert!(first.tickets.resolved_count() > 0);
    // Evidence ages on the simulated clock: 300 ticks never make a link
    // stale, whatever the wall-clock date.
    assert!(first
        .stats_history
        .all()
        .iter()
        .all(|snapshot| snapshot.stale == 0));
    assert_eq!(state(&first), state(&second));
}

/// RT-ARCH-775: a run binds the typed FabricDef identity, and a record
/// that carries the bare digest form is not reproducible evidence.
#[test]
fn run_manifest_binds_the_typed_fabric_identity() {
    use fabric_chaos::run::{
        decide, execute, manifest, ChaosRunPolicy, SeedPolicy, TimingPolicy, Verdict,
    };
    use fabric_trust::{fabric_def_identity, FabricDefIdentity, FABRIC_DEF_DIGEST_TAG};

    let fabric = fixture();
    let policy = ChaosRunPolicy {
        scenario: "rt775-identity".into(),
        chaos: active(),
        technician: TechnicianConfig::default(),
        seed: SeedPolicy::Explicit(11),
        timing: TimingPolicy::FixedStep,
        horizon: 20,
        window: TickWindow::new(2, 12).unwrap(),
        claim_reproducible: true,
    };
    let bound = manifest(&fabric, &policy).unwrap().graph_digest;
    let identity: FabricDefIdentity = bound.parse().expect("graph_digest is a typed identity");
    assert!(
        bound.starts_with(&format!("{FABRIC_DEF_DIGEST_TAG}:sha256:")),
        "{bound}"
    );
    assert_eq!(identity, fabric_def_identity(&fabric).unwrap());

    let first = execute(&fabric, &policy, &mut || 0).unwrap();
    let replay = execute(&fabric, &policy, &mut || 0).unwrap();
    assert_eq!(decide(&fabric, &first, &replay).unwrap(), Verdict::Accepted);

    let bare = |mut record: fabric_chaos::run::ChaosRunRecord| {
        record.policy.graph_digest = identity.bare_digest();
        record.aggregate.graph_digest = identity.bare_digest();
        record
    };
    assert_eq!(
        decide(&fabric, &bare(first), &bare(replay)).unwrap(),
        Verdict::Rejected
    );
}
