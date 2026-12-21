//! Regression for a broken fabric domain masked by host-local forwarding.

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract, StrandStatus,
    SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_validate::graph::{
    FabricOnlyNMinus1Resilience, FabricOnlyReachability, FullMeshReachability,
};
use fabric_validate::{GraphCheck, GraphContext};

#[derive(Default)]
struct Case {
    host_crossbars: bool,
    gpu_crossbars: bool,
    gpu_port_transit: bool,
    repair_plane_a: bool,
    explicit_domains: bool,
    panel_hops: bool,
    nic_bridge: bool,
    direct_nic_link: bool,
    repair_status: Option<StrandStatus>,
    malformed_virtual_bridge: bool,
    physical_crossbar_name: bool,
    nested_crossbar_owner: bool,
    nested_leaf_owner: bool,
    nested_nic_owner: bool,
    switch_owned_panel_port: bool,
    generic_switch_port: bool,
    /// Spell every hub edge as a physical cable (the earlier fixture
    /// encoding) instead of typed same-owner logical forwarding.
    hub_edges_as_cables: bool,
}

fn graph(case: Case) -> (tempfile::TempDir, FabricGraph) {
    let (directory, graph) = try_graph(case);
    (directory, graph.unwrap())
}

/// GraphIR v4+ stores hub incidence as `InternalForwarding` owned by the
/// hub's direct owner. Shapes the relation contract cannot express (a cable
/// on a hub, a cross-owner or GPU-owned hub) fail closed at build or open.
fn try_graph(case: Case) -> (tempfile::TempDir, Result<FabricGraph, String>) {
    assert!(!case.panel_hops || case.repair_plane_a);
    assert!(!case.malformed_virtual_bridge || case.repair_plane_a);
    assert!(!(case.nested_crossbar_owner || case.nested_leaf_owner) || case.repair_plane_a);
    let temporary = tempfile::tempdir().unwrap();
    let output = temporary.path().join("domain-fallback.graph");
    let mut builder = GraphBuilder::new(
        &output,
        TopologyMetadata {
            name: "broken-plane-a".into(),
            num_vertices: 9
                + if case.host_crossbars { 4 } else { 0 }
                + if case.gpu_crossbars { 6 } else { 0 }
                + if case.gpu_port_transit { 2 } else { 0 }
                + if case.repair_plane_a { 4 } else { 0 }
                + if case.panel_hops { 2 } else { 0 },
            estimated_edges: 6
                + if case.host_crossbars { 6 } else { 0 }
                + if case.gpu_crossbars { 8 } else { 0 }
                + if case.gpu_port_transit { 4 } else { 0 }
                + if case.repair_plane_a { 5 } else { 0 }
                + if case.panel_hops { 2 } else { 0 }
                + if case.nic_bridge { 2 } else { 0 }
                + if case.direct_nic_link { 1 } else { 0 },
        },
    )
    .unwrap();
    let mut devices = vec![
        ("host-a", HierarchyKind::Compute),
        ("host-b", HierarchyKind::Compute),
        ("plane-a-left", HierarchyKind::Switch),
        ("plane-a-right", HierarchyKind::Switch),
        ("plane-b-leaf", HierarchyKind::Switch),
    ];
    if case.nested_nic_owner {
        devices.insert(1, ("nic-shell", HierarchyKind::PatchPanel));
    }
    if case.nested_crossbar_owner || case.nested_leaf_owner {
        let left_index = devices
            .iter()
            .position(|(name, _)| *name == "plane-a-left")
            .unwrap();
        // A nested owner of a LeafPort must be a tiered switch itself
        // (RT-ARCH-763); a nested crossbar owner stays a patch panel.
        let nested_kind = if case.nested_leaf_owner {
            HierarchyKind::Switch
        } else {
            HierarchyKind::PatchPanel
        };
        devices.insert(left_index + 1, ("nested-left", nested_kind));
    }
    if case.panel_hops {
        devices.push(("patch-a", HierarchyKind::PatchPanel));
    }
    if case.gpu_crossbars || case.gpu_port_transit {
        devices.extend([("gpu-a", HierarchyKind::Gpu), ("gpu-b", HierarchyKind::Gpu)]);
    }
    let root = HierarchyNodeId::from_stable_name("domain-fallback-root");
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "domain-fallback-root",
    )];
    let mut sibling_orders = std::collections::BTreeMap::<&str, u32>::new();
    hierarchy.extend(
        devices
            .into_iter()
            .enumerate()
            .map(|(index, (name, kind))| {
                let parent_name = match name {
                    "nic-shell" => "host-a",
                    "nested-left" => "plane-a-left",
                    _ => "domain-fallback-root",
                };
                let sibling_order = sibling_orders.entry(parent_name).or_default();
                let ordinal = *sibling_order;
                *sibling_order += 1;
                // Switches owning LeafPorts are tiered leaves (RT-ARCH-763).
                // A switch that owns a GenericPort is untiered, and all its
                // ports are then GenericPort.
                let untiered = case.generic_switch_port && name == "plane-a-left";
                let tier =
                    (kind == HierarchyKind::Switch && !untiered).then(|| SwitchTierAssignment {
                        ordinal: 0,
                        role: SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    });
                HierarchyNodeSpec::new(
                    HierarchyNodeId::from_stable_name(name),
                    Some(HierarchyNodeId::from_stable_name(parent_name)),
                    kind,
                    ordinal,
                    index as u32 + 1,
                    name,
                )
                .with_switch_tier(tier)
            }),
    );
    let reachability_scope = if case.explicit_domains {
        ReachabilityScopeContract::Domains(vec![
            ReachabilityDomain::new(vec![
                VertexId::from_path("host-a.nic0"),
                VertexId::from_path("host-b.nic0"),
            ]),
            ReachabilityDomain::new(vec![
                VertexId::from_path("host-a.nic1"),
                VertexId::from_path("host-b.nic1"),
            ]),
        ])
    } else {
        ReachabilityScopeContract::Global
    };
    builder
        .set_typed_identity(hierarchy, reachability_scope)
        .unwrap();

    let mut vertices = vec![
        ("host-a.nic0", NodeType::ComputeNic, "host-a"),
        ("host-a.nic1", NodeType::ComputeNic, "host-a"),
        ("host-b.nic0", NodeType::ComputeNic, "host-b"),
        ("host-b.nic1", NodeType::ComputeNic, "host-b"),
        ("plane-a-left.p0", NodeType::LeafPort, "plane-a-left"),
        ("plane-a-right.p0", NodeType::LeafPort, "plane-a-right"),
        ("plane-b-leaf.p0", NodeType::LeafPort, "plane-b-leaf"),
        ("plane-b-leaf.p1", NodeType::LeafPort, "plane-b-leaf"),
        (
            "plane-b-leaf#crossbar",
            NodeType::CrossbarPort,
            "plane-b-leaf",
        ),
    ];
    if case.repair_plane_a {
        vertices.extend([
            ("plane-a-left.p1", NodeType::LeafPort, "plane-a-left"),
            (
                "plane-a-left#crossbar",
                NodeType::CrossbarPort,
                "plane-a-left",
            ),
            ("plane-a-right.p1", NodeType::LeafPort, "plane-a-right"),
            (
                "plane-a-right#crossbar",
                NodeType::CrossbarPort,
                "plane-a-right",
            ),
        ]);
    }
    if case.panel_hops {
        vertices.extend([
            ("patch-a.p0", NodeType::PatchPanelPort, "patch-a"),
            ("patch-a.p1", NodeType::PatchPanelPort, "patch-a"),
        ]);
    }
    if case.host_crossbars {
        for host in ["host-a", "host-b"] {
            vertices.push((
                if host == "host-a" {
                    "host-a.nvlink0"
                } else {
                    "host-b.nvlink0"
                },
                NodeType::GenericPort,
                host,
            ));
            vertices.push((
                if host == "host-a" {
                    "host-a#crossbar"
                } else {
                    "host-b#crossbar"
                },
                NodeType::CrossbarPort,
                host,
            ));
        }
    }
    if case.gpu_crossbars {
        for gpu in ["gpu-a", "gpu-b"] {
            for suffix in ["p0", "p1"] {
                vertices.push((
                    if gpu == "gpu-a" {
                        if suffix == "p0" {
                            "gpu-a.p0"
                        } else {
                            "gpu-a.p1"
                        }
                    } else if suffix == "p0" {
                        "gpu-b.p0"
                    } else {
                        "gpu-b.p1"
                    },
                    NodeType::GenericPort,
                    gpu,
                ));
            }
            vertices.push((
                if gpu == "gpu-a" {
                    "gpu-a#crossbar"
                } else {
                    "gpu-b#crossbar"
                },
                NodeType::CrossbarPort,
                gpu,
            ));
        }
    }
    for (path, _, owner) in &mut vertices {
        if case.nested_nic_owner && *path == "host-a.nic0" {
            *owner = "nic-shell";
        }
        if case.nested_crossbar_owner && *path == "plane-a-left#crossbar" {
            *owner = "nested-left";
        }
        if case.nested_leaf_owner && *path == "plane-a-left.p1" {
            *owner = "nested-left";
        }
    }
    if case.switch_owned_panel_port {
        for (path, kind, _) in &mut vertices {
            if *path == "plane-a-left.p1" {
                *kind = NodeType::PatchPanelPort;
            }
        }
    }
    if case.generic_switch_port {
        // An untiered switch has only GenericPorts (RT-ARCH-763), so both
        // plane-a-left ports become GenericPort.
        for (path, kind, _) in &mut vertices {
            if *path == "plane-a-left.p0" || *path == "plane-a-left.p1" {
                *kind = NodeType::GenericPort;
            }
        }
    }
    if case.gpu_port_transit {
        vertices.extend([
            ("gpu-a.p0", NodeType::GenericPort, "gpu-a"),
            ("gpu-b.p0", NodeType::GenericPort, "gpu-b"),
        ]);
    }
    let owners: std::collections::HashMap<&str, &str> = vertices
        .iter()
        .map(|(path, _, owner)| (*path, *owner))
        .collect();
    for (path, kind, owner) in vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(kind, path)
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();

    let mut edges = vec![
        ("host-a.nic0", "plane-a-left.p0"),
        ("host-b.nic0", "plane-a-right.p0"),
        ("host-a.nic1", "plane-b-leaf.p0"),
        ("host-b.nic1", "plane-b-leaf.p1"),
        ("plane-b-leaf.p0", "plane-b-leaf#crossbar"),
        ("plane-b-leaf.p1", "plane-b-leaf#crossbar"),
    ];
    if case.repair_plane_a {
        edges.extend([
            ("plane-a-left.p0", "plane-a-left#crossbar"),
            ("plane-a-left.p1", "plane-a-left#crossbar"),
            ("plane-a-right.p0", "plane-a-right#crossbar"),
            ("plane-a-right.p1", "plane-a-right#crossbar"),
        ]);
        if case.panel_hops {
            edges.extend([
                ("plane-a-left.p1", "patch-a.p0"),
                ("patch-a.p0", "patch-a.p1"),
                ("patch-a.p1", "plane-a-right.p1"),
            ]);
        } else if case.malformed_virtual_bridge {
            edges.push(("plane-a-left#crossbar", "plane-a-right.p1"));
        } else {
            edges.push(("plane-a-left.p1", "plane-a-right.p1"));
        }
    }
    if case.nic_bridge {
        edges.extend([
            ("plane-a-left.p0", "host-a.nic1"),
            ("plane-a-right.p0", "host-b.nic1"),
        ]);
    }
    if case.direct_nic_link {
        edges.push(("host-a.nic0", "host-b.nic0"));
    }
    if case.host_crossbars {
        edges.extend([
            ("host-a.nic0", "host-a#crossbar"),
            ("host-a.nic1", "host-a#crossbar"),
            ("host-a.nvlink0", "host-a#crossbar"),
            ("host-b.nic0", "host-b#crossbar"),
            ("host-b.nic1", "host-b#crossbar"),
            ("host-b.nvlink0", "host-b#crossbar"),
        ]);
    }
    if case.gpu_crossbars {
        edges.extend([
            ("host-a.nic0", "gpu-a.p0"),
            ("host-a.nic1", "gpu-a.p1"),
            ("gpu-a.p0", "gpu-a#crossbar"),
            ("gpu-a.p1", "gpu-a#crossbar"),
            ("host-b.nic0", "gpu-b.p0"),
            ("host-b.nic1", "gpu-b.p1"),
            ("gpu-b.p0", "gpu-b#crossbar"),
            ("gpu-b.p1", "gpu-b#crossbar"),
        ]);
    }
    if case.gpu_port_transit {
        // A GPU cannot own a forwarding hub, so GPU transit is one GPU port
        // that both of a host's NICs are physically cabled to.
        edges.extend([
            ("host-a.nic0", "gpu-a.p0"),
            ("host-a.nic1", "gpu-a.p0"),
            ("host-b.nic0", "gpu-b.p0"),
            ("host-b.nic1", "gpu-b.p0"),
        ]);
    }
    for (index, (left, right)) in edges.into_iter().enumerate() {
        let hub = [left, right]
            .into_iter()
            .find(|path| path.ends_with("#crossbar"));
        if let Some(hub) = hub.filter(|_| !case.hub_edges_as_cables) {
            let owner = HierarchyNodeId::from_stable_name(owners[hub]);
            let (a, b) = (VertexId::from_path(left), VertexId::from_path(right));
            builder
                .add_forwarding_edge(EdgeId::from_vertices(a, b, 0), a, b, owner)
                .unwrap();
            continue;
        }
        let crossbar_owner = left
            .strip_suffix("#crossbar")
            .or_else(|| right.strip_suffix("#crossbar"));
        let (cable_id, length_cm) = match crossbar_owner {
            Some(owner) => (format!("CROSSBAR:{owner}"), 0),
            None => (format!("physical-{index}"), 100),
        };
        let cable_id = if case.physical_crossbar_name
            && (left, right) == ("plane-a-left.p1", "plane-a-right.p1")
        {
            "CROSSBAR:opaque-switch".to_string()
        } else {
            cable_id
        };
        let mut attrs = EdgeAttrs::new(cable_id, 0, length_cm);
        if (left, right) == ("plane-a-left.p1", "plane-a-right.p1") {
            if let Some(status) = case.repair_status {
                attrs = attrs.with_status(status);
            }
        }
        builder
            .add_edge(
                EdgeId::from_vertices(VertexId::from_path(left), VertexId::from_path(right), 0),
                VertexId::from_path(left),
                VertexId::from_path(right),
                attrs,
            )
            .unwrap();
    }
    let graph = builder
        .finish()
        .map_err(|error| error.to_string())
        .and_then(|_| FabricGraph::open(&output).map_err(|error| error.to_string()));
    (temporary, graph)
}

const CABLE_ON_HUB: &str = "physical cable edge cannot attach to an internal forwarding hub";
const FORWARDING_SHAPE: &str = "logical forwarding must connect one hub to a same-owner port";

fn assert_rejected(case: Case, expected: &str) {
    let (_directory, graph) = try_graph(case);
    let error = graph
        .err()
        .expect("relation-contract violation must fail closed");
    assert!(error.contains(expected), "{error}");
}

#[test]
fn broken_plane_does_not_pass_through_another_plane_via_host_crossbar() {
    let (_control_directory, control) = graph(Case {
        explicit_domains: true,
        ..Default::default()
    });
    let without_fallback = FullMeshReachability.check(&GraphContext { graph: &control });
    assert!(
        !without_fallback.passed,
        "control must expose the broken plane"
    );

    let (_directory, graph) = graph(Case {
        host_crossbars: true,
        explicit_domains: true,
        ..Default::default()
    });
    let with_fallback = FullMeshReachability.check(&GraphContext { graph: &graph });
    assert!(
        with_fallback.passed,
        "the established positive-domain check permits host transit"
    );
    let fabric_only = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        !fabric_only.passed,
        "broken plane A was accepted through a host crossbar and connected plane B: {}",
        fabric_only.message
    );
    assert_eq!(fabric_only.check_name(), "graph.fabric_only_reachability");
}

#[test]
fn connected_plane_passes_through_switch_crossbars() {
    let (_directory, graph) = graph(Case {
        host_crossbars: true,
        repair_plane_a: true,
        explicit_domains: true,
        ..Default::default()
    });
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        result.passed,
        "repaired fabric plane should pass: {}",
        result.message
    );
}

#[test]
fn connected_plane_passes_through_patch_panel_ports() {
    let (_directory, graph) = graph(Case {
        host_crossbars: true,
        repair_plane_a: true,
        explicit_domains: true,
        panel_hops: true,
        ..Default::default()
    });
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        result.passed,
        "panel-hop fabric path should pass: {}",
        result.message
    );
}

#[test]
fn fabric_n_minus_1_accepts_valid_two_peer_panel_path_before_switch_removal() {
    let (_directory, graph) = graph(Case {
        repair_plane_a: true,
        explicit_domains: true,
        panel_hops: true,
        ..Default::default()
    });
    let result = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "single-homed planes are not N-1 resilient");
    assert_eq!(result.details.as_ref().unwrap()["failed_switches"], 3);
    assert!(!result.message.contains("PatchPanelPort"));
}

#[test]
fn multihomed_compute_nic_cannot_bridge_disjoint_fabrics() {
    let (_directory, graph) = graph(Case {
        nic_bridge: true,
        explicit_domains: true,
        ..Default::default()
    });
    assert!(
        FullMeshReachability
            .check(&GraphContext { graph: &graph })
            .passed
    );
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        !result.passed,
        "intermediate NIC transit passed: {}",
        result.message
    );
}

#[test]
fn direct_compute_nic_cable_is_a_valid_terminal_path() {
    let (_directory, graph) = graph(Case {
        direct_nic_link: true,
        explicit_domains: true,
        ..Default::default()
    });
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        result.passed,
        "direct NIC-to-NIC cable failed: {}",
        result.message
    );
}

#[test]
fn gpu_owned_crossbar_cannot_bridge_disjoint_fabrics() {
    // A GPU-owned forwarding hub is unrepresentable in GraphIR v4+, in either
    // encoding.
    assert_rejected(
        Case {
            gpu_crossbars: true,
            explicit_domains: true,
            ..Default::default()
        },
        FORWARDING_SHAPE,
    );
    assert_rejected(
        Case {
            gpu_crossbars: true,
            explicit_domains: true,
            hub_edges_as_cables: true,
            ..Default::default()
        },
        CABLE_ON_HUB,
    );
    // The representable GPU transit shape still cannot bridge the fabrics.
    let (_directory, graph) = graph(Case {
        gpu_port_transit: true,
        explicit_domains: true,
        ..Default::default()
    });
    assert!(
        FullMeshReachability
            .check(&GraphContext { graph: &graph })
            .passed
    );
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "GPU transit passed: {}", result.message);
}

#[test]
fn failed_or_maintenance_strand_cannot_repair_a_domain() {
    for status in [StrandStatus::Failed, StrandStatus::Maintenance] {
        let (_directory, graph) = graph(Case {
            repair_plane_a: true,
            explicit_domains: true,
            repair_status: Some(status),
            ..Default::default()
        });
        assert!(
            FullMeshReachability
                .check(&GraphContext { graph: &graph })
                .passed
        );
        let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
        assert!(
            !result.passed,
            "{status:?} strand passed: {}",
            result.message
        );
    }
}

#[test]
fn degraded_strand_can_repair_a_domain() {
    let (_directory, graph) = graph(Case {
        repair_plane_a: true,
        explicit_domains: true,
        repair_status: Some(StrandStatus::Degraded),
        ..Default::default()
    });
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        result.passed,
        "Degraded strand should remain usable: {}",
        result.message
    );
}

#[test]
fn cross_owner_virtual_edge_does_not_repair_a_domain() {
    // A hub edge to another switch's port can be neither logical forwarding
    // nor a physical cable, so the graph cannot be opened at all.
    assert_rejected(
        Case {
            repair_plane_a: true,
            explicit_domains: true,
            malformed_virtual_bridge: true,
            ..Default::default()
        },
        FORWARDING_SHAPE,
    );
    assert_rejected(
        Case {
            repair_plane_a: true,
            explicit_domains: true,
            malformed_virtual_bridge: true,
            hub_edges_as_cables: true,
            ..Default::default()
        },
        CABLE_ON_HUB,
    );
}

#[test]
fn physical_cable_named_crossbar_is_not_treated_as_virtual() {
    let (_directory, graph) = graph(Case {
        repair_plane_a: true,
        explicit_domains: true,
        physical_crossbar_name: true,
        ..Default::default()
    });
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        result.passed,
        "physical CROSSBAR-prefixed cable failed: {}",
        result.message
    );
}

#[test]
fn crossbar_nested_under_patch_panel_is_not_a_switch_crossbar() {
    // A hub owned by a nested PatchPanel cannot forward for its parent
    // switch's ports in GraphIR v4+, in either encoding.
    assert_rejected(
        Case {
            repair_plane_a: true,
            explicit_domains: true,
            nested_crossbar_owner: true,
            ..Default::default()
        },
        FORWARDING_SHAPE,
    );
    assert_rejected(
        Case {
            repair_plane_a: true,
            explicit_domains: true,
            nested_crossbar_owner: true,
            hub_edges_as_cables: true,
            ..Default::default()
        },
        CABLE_ON_HUB,
    );
}

#[test]
fn nested_leaf_port_cannot_forward_through_switch_crossbar() {
    // Forwarding requires a port directly owned by the hub's owner.
    assert_rejected(
        Case {
            repair_plane_a: true,
            explicit_domains: true,
            nested_leaf_owner: true,
            ..Default::default()
        },
        FORWARDING_SHAPE,
    );
    assert_rejected(
        Case {
            repair_plane_a: true,
            explicit_domains: true,
            nested_leaf_owner: true,
            hub_edges_as_cables: true,
            ..Default::default()
        },
        CABLE_ON_HUB,
    );
}

#[test]
fn switch_owned_panel_port_cannot_forward_through_switch_crossbar() {
    let (_directory, graph) = graph(Case {
        repair_plane_a: true,
        explicit_domains: true,
        switch_owned_panel_port: true,
        ..Default::default()
    });
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        !result.passed,
        "panel port crossbar forwarding passed: {}",
        result.message
    );
    assert!(result.message.contains("cross-owner switch crossbar"));
}

#[test]
fn switch_owned_generic_port_can_forward_through_switch_crossbar() {
    let (_directory, graph) = graph(Case {
        repair_plane_a: true,
        explicit_domains: true,
        generic_switch_port: true,
        ..Default::default()
    });
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        result.passed,
        "generic switch port forwarding failed: {}",
        result.message
    );
}

#[test]
fn required_compute_nic_nested_under_patch_panel_is_rejected() {
    let (_directory, graph) = graph(Case {
        repair_plane_a: true,
        explicit_domains: true,
        nested_nic_owner: true,
        ..Default::default()
    });
    assert!(
        FullMeshReachability
            .check(&GraphContext { graph: &graph })
            .passed
    );
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(
        !result.passed,
        "nested NIC owner passed: {}",
        result.message
    );
    assert!(result.message.contains("directly owned by a Compute"));
}

#[test]
fn global_scope_rejects_host_crossbar_fallback() {
    let (_directory, graph) = graph(Case {
        host_crossbars: true,
        ..Default::default()
    });
    assert!(
        FullMeshReachability
            .check(&GraphContext { graph: &graph })
            .passed
    );
    let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "host transit passed: {}", result.message);
    assert!(result.message.contains("global contract"));
}
