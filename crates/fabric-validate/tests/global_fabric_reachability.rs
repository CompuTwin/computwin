//! Persisted Global scope must enforce the same usable fabric paths as explicit domains.

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, StrandStatus, SwitchTierAssignment,
    SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_validate::graph::{
    FabricOnlyNMinus1Resilience, FabricOnlyReachability, FullMeshReachability,
};
use fabric_validate::{CheckSeverity, GraphCheck, GraphContext};

/// Leaf tier for a Switch that owns LeafPort vertices: role-typed ports need
/// a tiered owner (RT-ARCH-763).
fn leaf_tier() -> Option<SwitchTierAssignment> {
    Some(SwitchTierAssignment {
        ordinal: 0,
        role: SwitchTierRole::Leaf,
        name: "leaf".into(),
    })
}

fn nic(index: usize) -> VertexId {
    VertexId::from_path(&format!("global-host-{index}.nic0"))
}

fn switch_port(index: usize) -> VertexId {
    VertexId::from_path(&format!("global-switch.p{index}"))
}

fn add_edge(builder: &mut GraphBuilder, left: VertexId, right: VertexId, status: StrandStatus) {
    builder
        .add_edge(
            EdgeId::from_vertices(left, right, 0),
            left,
            right,
            EdgeAttrs::new(format!("cable-{}-{}", left, right), 0, 100).with_status(status),
        )
        .unwrap();
}

/// Independently authored two-port switch: each NIC is a terminal, and the
/// switch crossbar is the only possible transit path unless a direct cable exists.
fn global_graph(
    nics: usize,
    switch_links: [Option<StrandStatus>; 2],
    direct_link: Option<StrandStatus>,
) -> (tempfile::TempDir, FabricGraph) {
    assert!(nics <= 2);
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("global.graph");
    let edge_count = 2
        + switch_links[..nics]
            .iter()
            .filter(|link| link.is_some())
            .count()
        + usize::from(direct_link.is_some());
    let mut builder = GraphBuilder::new(
        &output,
        TopologyMetadata {
            name: "global-fabric-reachability".into(),
            num_vertices: (nics + 3) as u64,
            estimated_edges: edge_count as u64,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("global-root");
    let switch = HierarchyNodeId::from_stable_name("global-switch");
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "global-root",
    )];
    for index in 0..nics {
        hierarchy.push(HierarchyNodeSpec::new(
            HierarchyNodeId::from_stable_name(&format!("global-host-{index}")),
            Some(root),
            HierarchyKind::Compute,
            index as u32,
            (index + 1) as u32,
            format!("global-host-{index}"),
        ));
    }
    hierarchy.push(
        HierarchyNodeSpec::new(
            switch,
            Some(root),
            HierarchyKind::Switch,
            nics as u32,
            (nics + 1) as u32,
            "global-switch",
        )
        .with_switch_tier(leaf_tier()),
    );
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .unwrap();
    for index in 0..nics {
        builder
            .add_vertex(
                nic(index),
                VertexAttrs::new(NodeType::ComputeNic, format!("global-host-{index}.nic0"))
                    .with_parent_id(HierarchyNodeId::from_stable_name(&format!(
                        "global-host-{index}"
                    ))),
            )
            .unwrap();
    }
    for index in 0..2 {
        builder
            .add_vertex(
                switch_port(index),
                VertexAttrs::new(NodeType::LeafPort, format!("global-switch.p{index}"))
                    .with_parent_id(switch),
            )
            .unwrap();
    }
    let crossbar = VertexId::from_path("global-switch#crossbar");
    builder
        .add_vertex(
            crossbar,
            VertexAttrs::new(NodeType::CrossbarPort, "global-switch#crossbar")
                .with_parent_id(switch),
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    for index in 0..2 {
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(switch_port(index), crossbar, index as u16),
                switch_port(index),
                crossbar,
                switch,
            )
            .unwrap();
    }
    for (index, status) in switch_links.into_iter().take(nics).enumerate() {
        if let Some(status) = status {
            add_edge(&mut builder, nic(index), switch_port(index), status);
        }
    }
    if let Some(status) = direct_link {
        assert_eq!(nics, 2);
        add_edge(&mut builder, nic(0), nic(1), status);
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(&output).unwrap();
    let scope = graph.reachability_scope().unwrap();
    assert!(scope.is_global());
    assert_eq!(scope.domain_count(), 1);
    assert_eq!(scope.domain(0).unwrap().len(), nics);
    (directory, graph)
}

#[test]
fn global_scope_rejects_failed_and_maintenance_fabric_paths() {
    for status in [StrandStatus::Failed, StrandStatus::Maintenance] {
        let (_directory, graph) = global_graph(2, [Some(StrandStatus::Active), Some(status)], None);
        let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
        assert!(!result.passed, "{status:?}: {result:?}");
        assert_eq!(result.severity, CheckSeverity::Error);
        assert!(result
            .message
            .contains("unreachable through usable fabric paths"));
        let witness = &result.details.as_ref().unwrap()["sample_unreachable"][0];
        assert_eq!(witness["domain"], 0);
        assert_eq!(witness["source"], nic(0).to_string());
        assert_eq!(witness["unreachable"], nic(1).to_string());
    }
}

#[test]
fn global_scope_accepts_active_degraded_and_direct_cable_paths() {
    for status in [StrandStatus::Active, StrandStatus::Degraded] {
        let (_directory, graph) = global_graph(2, [Some(StrandStatus::Active), Some(status)], None);
        let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
        assert!(result.passed, "{status:?}: {result:?}");
        assert!(result.message.contains("global"));
    }
    let (_directory, graph) = global_graph(2, [None, None], Some(StrandStatus::Active));
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(result.passed, "direct cable: {result:?}");
    let (_directory, graph) = global_graph(2, [None, None], Some(StrandStatus::Failed));
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "failed direct cable: {result:?}");
}

/// RT-ARCH-772: with no compute NIC there is no NIC pair, so a fabric-only
/// pass would be vacuous. Zero NICs reports Info (not passed); one NIC has no
/// pair and still passes.
#[test]
fn global_scope_without_nics_is_not_a_fabric_only_pass() {
    let (_directory, graph) = global_graph(0, [None, None], None);
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "zero required NICs: {result:?}");
    assert_eq!(result.severity, CheckSeverity::Info);
    assert!(
        result.message.contains("no compute NIC endpoints"),
        "{result:?}"
    );

    let (_directory, graph) = global_graph(1, [None, None], None);
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(result.passed, "one required NIC: {result:?}");
    assert!(result.message.contains("global"));
    assert!(!result.message.contains("not evaluated"));
}

/// Switches (two ports and a crossbar each) and optional NIC-less computes
/// (one compute-owned generic port each), with no compute NIC at all.
/// `cabled` joins switch i's port 1 to switch i+1's port 0.
fn nicless_graph(
    switches: usize,
    cabled: bool,
    computes: usize,
) -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("nicless.graph");
    let mut builder = GraphBuilder::new(
        &output,
        TopologyMetadata {
            name: "nicless".into(),
            num_vertices: (switches * 3 + computes) as u64,
            estimated_edges: (switches * 3 + computes) as u64,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("nicless-root");
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "nicless-root",
    )];
    let switch_id = |i: usize| HierarchyNodeId::from_stable_name(&format!("sw{i}"));
    let compute_id = |i: usize| HierarchyNodeId::from_stable_name(&format!("host{i}"));
    for i in 0..switches {
        hierarchy.push(HierarchyNodeSpec::new(
            switch_id(i),
            Some(root),
            HierarchyKind::Switch,
            i as u32,
            (i + 1) as u32,
            format!("sw{i}"),
        ));
    }
    for i in 0..computes {
        hierarchy.push(HierarchyNodeSpec::new(
            compute_id(i),
            Some(root),
            HierarchyKind::Compute,
            (switches + i) as u32,
            (switches + i + 1) as u32,
            format!("host{i}"),
        ));
    }
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .unwrap();
    let port = |i: usize, p: usize| VertexId::from_path(&format!("sw{i}.p{p}"));
    let crossbar = |i: usize| VertexId::from_path(&format!("sw{i}#crossbar"));
    let gpu_port = |i: usize| VertexId::from_path(&format!("host{i}.nvlink0"));
    for i in 0..switches {
        for p in 0..2 {
            builder
                .add_vertex(
                    port(i, p),
                    VertexAttrs::new(NodeType::GenericPort, format!("sw{i}.p{p}"))
                        .with_parent_id(switch_id(i)),
                )
                .unwrap();
        }
        builder
            .add_vertex(
                crossbar(i),
                VertexAttrs::new(NodeType::CrossbarPort, format!("sw{i}#crossbar"))
                    .with_parent_id(switch_id(i)),
            )
            .unwrap();
    }
    for i in 0..computes {
        builder
            .add_vertex(
                gpu_port(i),
                VertexAttrs::new(NodeType::GenericPort, format!("host{i}.nvlink0"))
                    .with_parent_id(compute_id(i)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for i in 0..switches {
        for p in 0..2 {
            builder
                .add_forwarding_edge(
                    EdgeId::from_vertices(port(i, p), crossbar(i), 0),
                    port(i, p),
                    crossbar(i),
                    switch_id(i),
                )
                .unwrap();
        }
        if cabled && i + 1 < switches {
            add_edge(
                &mut builder,
                port(i, 1),
                port(i + 1, 0),
                StrandStatus::Active,
            );
        }
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(&output).unwrap();
    assert_eq!(
        graph.reachability_scope().unwrap().domain(0).unwrap().len(),
        0
    );
    (directory, graph)
}

#[test]
fn switch_only_global_design_requires_every_switch_connected() {
    let (_directory, graph) = nicless_graph(2, false, 0);
    let result = FullMeshReachability.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "{result:?}");
    assert_eq!(result.severity, CheckSeverity::Error);
    assert!(
        result
            .message
            .contains("2 switch devices form 2 disconnected groups"),
        "{result:?}"
    );
    let sample = &result.details.as_ref().unwrap()["sample_groups"];
    assert_eq!(sample.as_array().unwrap().len(), 2, "{result:?}");

    let (_directory, graph) = nicless_graph(2, true, 0);
    let result = FullMeshReachability.check(&GraphContext { graph: &graph });
    assert!(result.passed, "{result:?}");
    assert!(
        result
            .message
            .contains("all 2 switch devices are connected"),
        "{result:?}"
    );
}

#[test]
fn computes_without_nics_report_unassessed_reachability() {
    let (_directory, graph) = nicless_graph(1, true, 2);
    let ctx = GraphContext { graph: &graph };
    let result = FullMeshReachability.check(&ctx);
    assert!(!result.passed, "{result:?}");
    assert_eq!(result.severity, CheckSeverity::Warning);
    assert!(
        result.message.contains("reachability unassessed")
            || result.message.contains("reachability is unassessed"),
        "{result:?}"
    );
    for check in [
        &FabricOnlyReachability as &dyn GraphCheck,
        &FabricOnlyNMinus1Resilience,
    ] {
        let result = check.check(&ctx);
        assert!(!result.passed, "{result:?}");
        assert_eq!(result.severity, CheckSeverity::Info, "{result:?}");
    }

    // No switch and no compute: the check has no subject (RT-ARCH-799). That is
    // an explicit informational row, neither a failure nor a pass.
    let (_directory, graph) = nicless_graph(0, false, 0);
    let result = FullMeshReachability.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "{result:?}");
    assert_eq!(result.severity, CheckSeverity::Info);
    assert!(
        result.message.contains("no reachability subject"),
        "{result:?}"
    );
}
