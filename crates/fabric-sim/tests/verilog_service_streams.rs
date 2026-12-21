//! The unchanged simulation client consumes source-free native service resources.
use crate::support;
use fabric_model::internal_topology::TopologyEndpoint;
use fabric_sim::stream::{simulate_streams, StreamEndpoint, StreamStage, StreamWorkload};
use support::native_materialized as native;
#[test]
fn native_hdd_stream_preserves_every_stage_and_shared_resource_multiplicity() {
    let state = native("hdd-stream");
    let workload: StreamWorkload =
        serde_json::from_str(include_str!("fixtures/hdd-stream.workload.json")).unwrap();
    let result = simulate_streams(&state, &[workload.clone()]).unwrap();
    assert!(result.complete);
    let stream = &result.streams[0];
    assert_eq!(stream.rate_bytes_per_second, Some(150_000_000.0));
    assert_eq!(stream.modeled_payload_seconds, Some(10.0));
    assert_eq!(stream.stages.len(), 3);
    let steps: Vec<_> = stream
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
        assert!(steps.contains(&id), "missing stage {id}");
    }
    let repeated: Vec<_> = stream
        .demands
        .iter()
        .filter(|d| d.resource.id == "host_io" || d.resource.id == "memory")
        .collect();
    assert_eq!(repeated.len(), 4);
    assert!(repeated.iter().all(|d| d.bytes_per_payload_byte == 2));
    assert_eq!(
        stream
            .demands
            .iter()
            .find(|d| d.resource.id == "fabric_shared")
            .unwrap()
            .bytes_per_payload_byte,
        3
    );
    let mut second = workload.clone();
    second.id = "second".into();
    let contended = simulate_streams(&state, &[workload, second]).unwrap();
    assert!(contended.complete);
    for stream in contended.streams {
        assert_eq!(stream.rate_bytes_per_second, Some(75_000_000.0));
        assert_eq!(stream.modeled_payload_seconds, Some(20.0));
    }
}
#[test]
fn native_c_layout_pcie_label_does_not_create_unknown_nic_service_capacity() {
    let native = native("c-layout-machine");
    for (state, a, b) in [(&native, "Lab/A/machine/host", "Lab/B/machine/host")] {
        let endpoint = |owner: &str, component: &str, port: &str| StreamEndpoint::Internal {
            owner_path: owner.into(),
            endpoint: TopologyEndpoint {
                component: component.into(),
                port: Some(port.into()),
            },
        };
        let workload = |component: &str, port: &str| StreamWorkload {
            id: "unknown-nic".into(),
            payload_bytes: 1_000_000,
            stages: vec![StreamStage {
                id: "transfer".into(),
                from: endpoint(a, component, port),
                to: endpoint(b, component, port),
            }],
        };
        // The source does not connect the CPU's memory and I/O terminals.
        // Preserve that missing route instead of inventing a forwarding stage.
        assert_eq!(
            simulate_streams(state, &[workload("memory", "dram")]).unwrap_err(),
            "stage 'transfer' has no authored route"
        );
        let result = simulate_streams(state, &[workload("nic", "pcie")]).unwrap();
        assert!(!result.complete);
        assert!(result.streams[0].rate_bytes_per_second.is_none());
        assert!(result.streams[0].modeled_payload_seconds.is_none());
        assert_eq!(
            result
                .unknown_resources
                .iter()
                .filter(|r| r.id == "nic_service")
                .count(),
            2
        );
    }
}
