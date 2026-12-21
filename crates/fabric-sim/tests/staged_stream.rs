use crate::support;
use fabric_sim::stream::{simulate_streams, StreamWorkload};

fn fixture() -> (fabric_model::MaterializedView, StreamWorkload) {
    let state = support::native_materialized("hdd-stream");
    let workload = serde_json::from_str(include_str!("fixtures/hdd-stream.workload.json")).unwrap();
    (state, workload)
}

#[test]
fn all_bus_stages_are_traversed_and_repeated_resources_are_counted() {
    let (state, workload) = fixture();
    let result = simulate_streams(&state, &[workload]).unwrap();
    assert_eq!(result.model, "computwin.staged_stream.steady_state.v1");
    assert!(result.complete);
    let stream = &result.streams[0];
    assert_eq!(stream.rate_bytes_per_second, Some(150_000_000.0));
    assert_eq!(stream.modeled_payload_seconds, Some(10.0));
    assert_eq!(stream.stages.len(), 3);
    let ids: Vec<_> = stream
        .stages
        .iter()
        .flat_map(|s| &s.steps)
        .map(|s| s.id.as_str())
        .collect();
    for id in [
        "sata",
        "storage_pcie",
        "root_storage",
        "memory",
        "bridge_up",
        "bridge",
        "bridge_down",
        "nic",
        "leaf_forwarding",
    ] {
        assert!(ids.contains(&id), "missing traversal: {id}");
    }
    for demand in stream
        .demands
        .iter()
        .filter(|d| d.resource.id == "host_io" || d.resource.id == "memory")
    {
        assert_eq!(demand.bytes_per_payload_byte, 2);
    }
    assert_eq!(
        stream
            .demands
            .iter()
            .find(|d| d.resource.id == "fabric_shared")
            .unwrap()
            .bytes_per_payload_byte,
        3
    );
    assert_eq!(stream.bottlenecks.len(), 2);
    assert!(stream.bottlenecks.iter().all(|r| r.id == "host_io"));
}

#[test]
fn second_stream_contends_for_the_same_root_io_resources() {
    let (state, first) = fixture();
    let mut second = first.clone();
    second.id = "second-stream".into();
    let result = simulate_streams(&state, &[first, second]).unwrap();
    assert!(result.complete);
    for stream in result.streams {
        assert_eq!(stream.rate_bytes_per_second, Some(75_000_000.0));
        assert_eq!(stream.modeled_payload_seconds, Some(20.0));
    }
}

#[test]
fn disk_limited_stream_releases_remaining_capacity_to_another_transfer() {
    let (mut state, first) = fixture();
    let topology = state.internal_topology.as_mut().unwrap();
    topology.instances[0]
        .topology
        .resources
        .iter_mut()
        .find(|r| r.id == "disk")
        .unwrap()
        .capacity_bytes_per_second = Some(50_000_000);
    topology.fabric.resources[0].capacity_bytes_per_second = Some(900_000_000);
    let mut memory_transfer = first.clone();
    memory_transfer.id = "memory-transfer".into();
    memory_transfer.stages = vec![memory_transfer.stages[1].clone()];
    let result = simulate_streams(&state, &[first, memory_transfer]).unwrap();
    assert_eq!(result.streams[0].rate_bytes_per_second, Some(50_000_000.0));
    assert_eq!(result.streams[1].rate_bytes_per_second, Some(200_000_000.0));
    assert!(result.streams[0].bottlenecks.iter().all(|r| r.id == "disk"));
    assert!(result.streams[1]
        .bottlenecks
        .iter()
        .all(|r| r.id == "host_io"));
}

#[test]
fn changing_an_authored_shared_fabric_capacity_changes_the_bottleneck() {
    let (mut state, workload) = fixture();
    state.internal_topology.as_mut().unwrap().fabric.resources[0].capacity_bytes_per_second =
        Some(90_000_000);
    let result = simulate_streams(&state, &[workload]).unwrap();
    assert_eq!(result.streams[0].rate_bytes_per_second, Some(30_000_000.0));
    assert_eq!(result.streams[0].bottlenecks[0].id, "fabric_shared");
}

#[test]
fn missing_capacity_or_unmodeled_link_never_produces_a_complete_estimate() {
    for unmodeled in [false, true] {
        let (mut state, workload) = fixture();
        let topology = &mut state.internal_topology.as_mut().unwrap().instances[0].topology;
        if unmodeled {
            topology.links[0].resources.clear();
        } else {
            topology.resources[0].capacity_bytes_per_second = None;
        }
        let result = simulate_streams(&state, &[workload]).unwrap();
        assert!(!result.complete);
        assert_eq!(result.unknown_resources.len(), 1);
        assert!(result.streams[0].rate_bytes_per_second.is_none());
        assert!(result.streams[0].modeled_payload_seconds.is_none());
        assert!(result.streams[0]
            .known_solo_upper_bound_bytes_per_second
            .is_some());
    }
}

#[test]
fn removing_any_required_internal_link_breaks_a_stage() {
    let (state, workload) = fixture();
    for instance in 0..2 {
        let links = &state.internal_topology.as_ref().unwrap().instances[instance]
            .topology
            .links;
        for index in 0..links.len() {
            let mut cut = state.clone();
            let removed = cut.internal_topology.as_mut().unwrap().instances[instance]
                .topology
                .links
                .remove(index);
            let error = simulate_streams(&cut, &[workload.clone()]).expect_err(&removed.id);
            assert!(error.contains("no authored route"), "{removed:?}: {error}");
        }
    }
    let mut cut = state.clone();
    cut.internal_topology
        .as_mut()
        .unwrap()
        .fabric
        .transits
        .clear();
    assert!(simulate_streams(&cut, &[workload])
        .unwrap_err()
        .contains("no authored route"));
}

#[test]
fn routing_is_stable_when_authored_lists_are_reordered() {
    let (mut state, workload) = fixture();
    let first =
        serde_json::to_value(simulate_streams(&state, &[workload.clone()]).unwrap()).unwrap();
    let t = state.internal_topology.as_mut().unwrap();
    t.instances.reverse();
    t.fabric_links.reverse();
    t.fabric.transits.reverse();
    for i in &mut t.instances {
        i.topology.links.reverse();
        i.topology.resources.reverse();
        i.topology.components.reverse();
    }
    let second = serde_json::to_value(simulate_streams(&state, &[workload]).unwrap()).unwrap();
    assert_eq!(first, second);
}

#[test]
fn unknown_endpoints_and_discontinuous_stages_fail_explicitly() {
    let (state, mut workload) = fixture();
    workload.stages[1].from = workload.stages[0].from.clone();
    assert!(simulate_streams(&state, &[workload])
        .unwrap_err()
        .contains("not contiguous"));
}
