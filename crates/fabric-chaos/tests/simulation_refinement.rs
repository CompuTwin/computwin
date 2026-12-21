//! RT-ARCH-054 engine trace emitter for the SimulationTransition refinement check.
//!
//! Run through `python3 formal/tla/check_simulation_refinement.py`, which sets
//! `COMPUTWIN_SIM_REFINEMENT_OUT`, maps each trace onto SimulationTransition.tla
//! and model-checks it with TLC. Without that variable the test only exercises
//! the emitter. It deliberately asserts no verdicts: the spec is the oracle.
//!
//! The `independent` block is computed here from the checked GraphIR, not by
//! the engine: its digest, every persisted connection identity, the requested
//! window and the whole-fabric reconciliation domain.
//!
//! `execute` only produces typed, labelled records. The `path-identity` and
//! `unlabelled-aggregate` cases are foreign records: an engine record projected
//! here the way another producer would declare it (path-reconstructed
//! identities, or aggregates without window and domain), so the trace shows
//! how `decide` judges such records.
use std::path::PathBuf;

use fabric_chaos::config::{ChaosConfig, TechnicianConfig};
use fabric_chaos::run::{
    decide, execute, AggregationPolicy, ChaosRunPolicy, ChaosRunRecord, IdentityPolicy, SeedPolicy,
    TickWindow, TimingPolicy, Verdict,
};
use fabric_model::FabricDef;

mod support;
use serde_json::{json, Value};

const SCENARIO: &str = "rt054-cable-cut-mix";
const HORIZON: u64 = 60;
const WINDOW: (u64, u64) = (10, 50);
const TICK_MICROS: u64 = 1_000;

fn fixture() -> FabricDef {
    support::native_fabric("onboarding-leaf-spine")
}

fn independent(fabric: &FabricDef) -> Value {
    json!({
        "graph_digest": fabric_trust::fabric_def_identity(fabric).expect("digest").to_string(),
        "scenario": SCENARIO,
        "requested_window": {"start": WINDOW.0, "stop": WINDOW.1},
        "domain": {"kind": "whole-desired-fabric", "lens": "desired-only",
                   "desired_links": fabric.connections.len()},
        "persisted_identities": fabric.connections.iter()
            .map(|c| c.canonical_cable_identity())
            .chain(fabric.transceivers.iter().map(|t| t.id.clone()))
            .collect::<Vec<_>>(),
    })
}

fn policy(seed: SeedPolicy, event_probability: f64) -> ChaosRunPolicy {
    ChaosRunPolicy {
        scenario: SCENARIO.to_string(),
        chaos: ChaosConfig {
            event_probability,
            ..Default::default()
        },
        technician: TechnicianConfig {
            travel_ticks: 2,
            repair_ticks: 3,
            error_rate: 0.1,
        },
        seed,
        timing: TimingPolicy::FixedStep,
        horizon: HORIZON,
        window: TickWindow::new(WINDOW.0, WINDOW.1).unwrap(),
        claim_reproducible: true,
    }
}

/// A wall clock frozen at `micros`: the host sees that much time elapsed.
fn frozen(micros: u64) -> impl FnMut() -> u64 {
    move || micros
}

fn trace_execution(record: &ChaosRunRecord) -> Value {
    let mut value = serde_json::to_value(record).unwrap();
    value.as_object_mut().unwrap().remove("policy");
    value
}

fn trace_policy(record: &ChaosRunRecord) -> Value {
    let p = &record.policy;
    json!({
        "graph_digest": p.graph_digest,
        "scenario": p.scenario,
        "seed": match p.seed { SeedPolicy::Explicit(s) => json!(s), SeedPolicy::Unseeded => Value::Null },
        "timing": match p.timing {
            TimingPolicy::FixedStep => "fixed-step",
            TimingPolicy::WallClock { .. } => "wall-clock",
        },
        "identity": match p.identity {
            IdentityPolicy::TypedPersisted => "typed-persisted",
            IdentityPolicy::PathReconstructed => "path-reconstructed",
        },
        "aggregation": match p.aggregation {
            AggregationPolicy::WindowAndDomain => "window-and-domain",
            AggregationPolicy::Unlabelled => "unlabelled",
        },
        "window": p.window,
        "domain": p.domain,
        "claim_reproducible": p.claim_reproducible,
    })
}

/// How a case's records reach `decide`.
#[derive(Clone, Copy)]
enum Producer {
    Engine,
    /// Another producer that rebuilds identities from endpoint port paths.
    ForeignPathIdentity,
    /// Another producer whose aggregates state no window or domain.
    ForeignUnlabelled,
}

fn project(fabric: &FabricDef, producer: Producer, mut record: ChaosRunRecord) -> ChaosRunRecord {
    match producer {
        Producer::Engine => {}
        Producer::ForeignPathIdentity => {
            record.policy.identity = IdentityPolicy::PathReconstructed;
            for event in &mut record.events {
                for identity in event.identities.iter_mut().flatten() {
                    *identity = fabric
                        .connections
                        .iter()
                        .find(|c| c.canonical_cable_identity() == *identity)
                        .map(|c| format!("path:{}|{}", c.src_path, c.dst_path))
                        .unwrap_or_else(|| format!("path:{identity}"));
                }
            }
        }
        Producer::ForeignUnlabelled => {
            record.policy.aggregation = AggregationPolicy::Unlabelled;
            record.aggregate.window = None;
            record.aggregate.domain = None;
        }
    }
    record
}

#[test]
fn emit_simulation_refinement_traces() {
    let out = std::env::var_os("COMPUTWIN_SIM_REFINEMENT_OUT").map(PathBuf::from);
    let fabric = fixture();
    let oracle = independent(&fabric);
    let budget = HORIZON * TICK_MICROS;

    let wall = |seed| ChaosRunPolicy {
        timing: TimingPolicy::WallClock {
            tick_micros: TICK_MICROS,
        },
        ..policy(seed, 0.5)
    };
    let seeded = |seed| policy(SeedPolicy::Explicit(seed), 0.5);
    // (name, policy, producer, clock reading of the first execution, of the replay)
    let cases: Vec<(&str, ChaosRunPolicy, Producer, u64, u64)> = vec![
        ("seeded-a", seeded(11), Producer::Engine, 0, 0),
        ("seeded-b", seeded(29), Producer::Engine, 0, 0),
        (
            "unseeded-quiet",
            policy(SeedPolicy::Unseeded, 0.0),
            Producer::Engine,
            0,
            0,
        ),
        (
            "unseeded-active",
            policy(SeedPolicy::Unseeded, 0.5),
            Producer::Engine,
            0,
            0,
        ),
        (
            "wall-clock-coincident",
            wall(SeedPolicy::Explicit(11)),
            Producer::Engine,
            budget,
            budget,
        ),
        (
            "wall-clock-drift",
            wall(SeedPolicy::Explicit(11)),
            Producer::Engine,
            budget,
            budget + TICK_MICROS,
        ),
        (
            "path-identity",
            seeded(11),
            Producer::ForeignPathIdentity,
            0,
            0,
        ),
        (
            "unlabelled-aggregate",
            seeded(11),
            Producer::ForeignUnlabelled,
            0,
            0,
        ),
    ];
    for (name, run, producer, first_clock, replay_clock) in cases {
        let first = execute(&fabric, &run, &mut frozen(first_clock)).expect("first execution");
        let replay = execute(&fabric, &run, &mut frozen(replay_clock)).expect("replay");
        let first = project(&fabric, producer, first);
        let replay = project(&fabric, producer, replay);
        let verdict = match decide(&fabric, &first, &replay).expect("decision") {
            Verdict::Accepted => "accepted",
            Verdict::Rejected => "rejected",
        };
        let trace = json!({
            "schema": "computwin.sim-refinement-trace/v1",
            "name": name,
            "independent": oracle,
            "policy": trace_policy(&first),
            "replay_policy": trace_policy(&replay),
            "executions": [trace_execution(&first), trace_execution(&replay)],
            "verdict": verdict,
        });
        if let Some(out) = &out {
            std::fs::write(
                out.join(format!("{name}.json")),
                serde_json::to_vec_pretty(&trace).unwrap(),
            )
            .unwrap();
        }
    }
}
