//! RT-ARCH-054 packet-simulation trace emitter for the SimulationTransition
//! refinement check (`python3 formal/tla/check_simulation_refinement.py`).
//!
//! The `independent` block is computed here, not by `fabric_sim::run`: the
//! graph artifact digest, every persisted placement identity (typed Rack,
//! else owning device), the persisted reachability scope and population, and
//! the expected per-placement window counters, recomputed from an un-reset execution as the difference of
//! cumulative counters at the window edges. The test asserts no verdicts.
//!
//! `execute` only produces typed, labelled records. `packet-path-identity` and
//! `packet-unlabelled` are foreign records: an engine record projected here the
//! way another producer would declare it (placements keyed by display label, or an
//! aggregate without window and domain), so the trace shows how `decide`
//! judges such records.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fabric_graph::{EdgeSink, TopologyMetadata};
use fabric_graph::{FabricGraph, GraphBuilder, HierarchyKind};
use fabric_sim::engine::{RoutingMode, SimEngine};
use fabric_sim::machines::UnifiedSm;
use fabric_sim::run::{
    decide, execute, hierarchy_identity, AggregationPolicy, IdentityPolicy, PacketRunPolicy,
    PacketRunRecord, TickWindow, Verdict,
};
use fabric_sim::scenarios::IncastScenario;
use fabric_sim::stats::StatFields;
use serde_json::{json, Value};
use tempfile::TempDir;

mod support;

const SCENARIO: &str = "rt054-incast";
const HORIZON: u64 = 40;
const WINDOW: (u64, u64) = (10, 30);

fn graph() -> (TempDir, Arc<FabricGraph>) {
    let fabric = support::native_fabric("onboarding-leaf-spine");
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("fixture.graph");
    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        &path,
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        &fabric,
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = Arc::new(FabricGraph::open(&path).unwrap());
    (dir, graph)
}

fn scenario() -> IncastScenario {
    IncastScenario {
        num_senders: 6,
        target_vertex: None,
        packet_size: 1500,
        send_interval: 1,
        duration_ticks: HORIZON,
        ..Default::default()
    }
}

fn policy() -> PacketRunPolicy {
    PacketRunPolicy {
        scenario_name: SCENARIO.to_string(),
        scenario: scenario(),
        routing: RoutingMode::FatTree,
        horizon: HORIZON,
        window: TickWindow {
            start: WINDOW.0,
            stop: WINDOW.1,
        },
        claim_reproducible: true,
    }
}

/// Placement of `vertex`, derived here: the owning device's nearest typed
/// Rack ancestor, else the owning device.
fn placement(graph: &FabricGraph, vertex: u32) -> fabric_graph::HierarchyNodeRef<'_> {
    let owner = graph
        .vertex(vertex)
        .expect("vertex")
        .parent_device()
        .expect("typed owner");
    owner.ancestor_of_kind(HierarchyKind::Rack).unwrap_or(owner)
}

/// Cumulative counters per placement after `ticks` transitions of an
/// un-reset run, summed here from per-vertex statistics and typed ownership
/// (not through `aggregate_by_placement`).
fn cumulative(graph: &Arc<FabricGraph>, ticks: u64) -> BTreeMap<String, (String, [u64; 7])> {
    let mut engine = SimEngine::new(Arc::clone(graph), UnifiedSm::new(), RoutingMode::FatTree)
        .expect("independent engine");
    scenario().configure(&mut engine).expect("scenario");
    engine.run(ticks);
    let mut racks: BTreeMap<String, (String, [u64; 7])> = BTreeMap::new();
    for (vertex, stat) in engine.stats().iter().enumerate() {
        let rack = placement(graph, vertex as u32);
        let entry = racks
            .entry(hierarchy_identity(rack.id()))
            .or_insert_with(|| (rack.label().to_string(), [0; 7]));
        entry.1[0] += 1;
        entry.1[1] += stat.packets_generated();
        entry.1[2] += stat.packets_blocked();
        entry.1[3] += stat.packets_forwarded();
        entry.1[4] += stat.packets_dropped();
        entry.1[5] += stat.packets_delivered();
        entry.1[6] += stat.packets_blackholed();
    }
    racks
}

fn independent(graph: &Arc<FabricGraph>) -> Value {
    let scope = graph.reachability_scope().unwrap();
    let racks: Vec<String> = (0..graph.num_vertices() as u32)
        .map(|vertex| hierarchy_identity(placement(graph, vertex).id()))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let before = cumulative(graph, WINDOW.0);
    let after = cumulative(graph, WINDOW.1);
    let mut expected = serde_json::Map::new();
    for (id, (label, end)) in &after {
        let start = before
            .get(id)
            .map(|(_, c)| *c)
            .unwrap_or([end[0], 0, 0, 0, 0, 0, 0]);
        let detail = json!({
            "vertex_count": end[0],
            "packets_generated": end[1] - start[1],
            "packets_blocked": end[2] - start[2],
            "packets_forwarded": end[3] - start[3],
            "packets_dropped": end[4] - start[4],
            "packets_delivered": end[5] - start[5],
            "packets_blackholed": end[6] - start[6],
        });
        expected.insert(id.clone(), detail.clone());
        expected.insert(label.clone(), detail);
    }
    json!({
        "graph_digest": fabric_trust::graph_artifact_digest(graph).unwrap(),
        "scenario": SCENARIO,
        "requested_window": {"start": WINDOW.0, "stop": WINDOW.1},
        "domain": {
            "kind": "whole-graph",
            "reachability_scope": if scope.is_global() { "global".to_string() }
                else { format!("domains:{}", scope.domain_count()) },
            "vertices": graph.num_vertices(),
            "routing": "fat-tree",
            "link_model": "unit-capacity",
        },
        "persisted_identities": racks,
        "expected_details": expected,
    })
}

fn trace_policy(record: &PacketRunRecord) -> Value {
    let p = &record.policy;
    json!({
        "graph_digest": p.graph_digest,
        "scenario": p.scenario,
        "seed": p.randomness,
        "timing": p.timing,
        "identity": p.identity,
        "aggregation": p.aggregation,
        "window": p.window,
        "domain": p.domain,
        "claim_reproducible": p.claim_reproducible,
    })
}

fn trace_execution(record: &PacketRunRecord) -> Value {
    let mut value = serde_json::to_value(record).unwrap();
    value.as_object_mut().unwrap().remove("policy");
    value
}

/// How a case's records reach `decide`.
#[derive(Clone, Copy)]
enum Producer {
    Engine,
    /// Another producer that keys placements by their display label.
    ForeignLabelIdentity,
    /// Another producer whose aggregate states no window or domain.
    ForeignUnlabelled,
}

fn project(
    graph: &FabricGraph,
    producer: Producer,
    mut record: PacketRunRecord,
) -> PacketRunRecord {
    match producer {
        Producer::Engine => {}
        Producer::ForeignLabelIdentity => {
            let labels: BTreeMap<String, String> = graph
                .hierarchy_nodes()
                .unwrap()
                .map(|node| (hierarchy_identity(node.id()), node.label().to_string()))
                .collect();
            record.policy.identity = IdentityPolicy::PathReconstructed;
            for event in &mut record.events {
                for identity in event.identities.iter_mut().flatten() {
                    // A non-persisted identity has no label; keep it as it is.
                    if let Some(label) = labels.get(identity.as_str()) {
                        *identity = label.clone();
                    }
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
fn emit_packet_refinement_traces() {
    let out = std::env::var_os("COMPUTWIN_SIM_REFINEMENT_OUT").map(PathBuf::from);
    let (_dir, graph) = graph();
    let oracle = independent(&graph);
    let cases = [
        ("packet-typed", Producer::Engine),
        ("packet-path-identity", Producer::ForeignLabelIdentity),
        ("packet-unlabelled", Producer::ForeignUnlabelled),
    ];
    for (name, producer) in cases {
        let run = policy();
        let first = execute(Arc::clone(&graph), &run).expect("first execution");
        let replay = execute(Arc::clone(&graph), &run).expect("replay");
        let first = project(&graph, producer, first);
        let replay = project(&graph, producer, replay);
        let verdict = match decide(&graph, &first, &replay).expect("decision") {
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
