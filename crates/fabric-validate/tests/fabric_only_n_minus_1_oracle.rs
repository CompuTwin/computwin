//! Exhaustive, authored-incidence oracle for fabric-only switch-removal resilience.
//!
//! Each mask independently selects the nine physical NIC-to-switch cables.
//! Every switch owns three separate ports and one internal crossbar, so two
//! NICs can communicate through a switch exactly when both attach to it.

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract, StrandStatus,
    SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_validate::graph::{
    FabricOnlyNMinus1PerNicResilience, FabricOnlyNMinus1Resilience, NMinus1Resilience,
};
use fabric_validate::{GraphCheck, GraphContext};

/// Leaf tier for a Switch that owns LeafPort vertices: role-typed ports need
/// a tiered owner (RT-ARCH-763).
fn leaf_tier() -> Option<SwitchTierAssignment> {
    Some(SwitchTierAssignment {
        ordinal: 0,
        role: SwitchTierRole::Leaf,
        name: "leaf".into(),
    })
}

const NICS: usize = 3;
const SWITCHES: usize = 3;
const VERTICES: u64 = (NICS + SWITCHES + NICS * SWITCHES) as u64;
const INCIDENCE_BITS: usize = NICS * SWITCHES;

fn nic_id(nic: usize) -> VertexId {
    VertexId::from_path(&format!("oracle-host-{nic}.nic0"))
}

fn switch_port_id(switch: usize, nic: usize) -> VertexId {
    VertexId::from_path(&format!("oracle-switch-{switch}.p{nic}"))
}

fn crossbar_id(switch: usize) -> VertexId {
    VertexId::from_path(&format!("oracle-switch-{switch}#crossbar"))
}

fn attached(mask: u16, nic: usize, switch: usize) -> bool {
    mask & (1 << (nic * SWITCHES + switch)) != 0
}

/// The expectation is derived only from the nine authored cable bits. A NIC
/// can terminate a path, but cannot forward between its attached switches.
fn expected_fabric_n_minus_1(mask: u16) -> bool {
    (0..SWITCHES).all(|removed| {
        (0..NICS).all(|left| {
            (left + 1..NICS).all(|right| {
                (0..SWITCHES).any(|switch| {
                    switch != removed
                        && attached(mask, left, switch)
                        && attached(mask, right, switch)
                })
            })
        })
    })
}

fn build_case(mask: u16, scope: ReachabilityScopeContract) -> (tempfile::TempDir, FabricGraph) {
    build_case_with_status(mask, scope, None)
}

fn build_case_with_status(
    mask: u16,
    scope: ReachabilityScopeContract,
    changed_cable: Option<(usize, usize, StrandStatus)>,
) -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("incidence.graph");
    let mut builder = GraphBuilder::new(
        &output,
        TopologyMetadata {
            name: format!("fabric-only-oracle-{mask:09b}"),
            num_vertices: VERTICES,
            estimated_edges: (NICS * SWITCHES) as u64 + mask.count_ones() as u64,
        },
    )
    .unwrap();

    let root = HierarchyNodeId::from_stable_name("fabric-only-oracle-root");
    let host_owners = std::array::from_fn::<_, NICS, _>(|nic| {
        HierarchyNodeId::from_stable_name(&format!("oracle-host-{nic}"))
    });
    let switch_owners = std::array::from_fn::<_, SWITCHES, _>(|switch| {
        HierarchyNodeId::from_stable_name(&format!("oracle-switch-{switch}"))
    });
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "fabric-only-oracle-root",
    )];
    for (nic, owner) in host_owners.iter().copied().enumerate() {
        hierarchy.push(HierarchyNodeSpec::new(
            owner,
            Some(root),
            HierarchyKind::Compute,
            nic as u32,
            (nic + 1) as u32,
            format!("oracle-host-{nic}"),
        ));
    }
    for (switch, owner) in switch_owners.iter().copied().enumerate() {
        hierarchy.push(
            HierarchyNodeSpec::new(
                owner,
                Some(root),
                HierarchyKind::Switch,
                (NICS + switch) as u32,
                (NICS + switch + 1) as u32,
                format!("oracle-switch-{switch}"),
            )
            .with_switch_tier(leaf_tier()),
        );
    }
    builder.set_typed_identity(hierarchy, scope).unwrap();

    for (nic, owner) in host_owners.iter().copied().enumerate() {
        let id = nic_id(nic);
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::ComputeNic, format!("oracle-host-{nic}.nic0"))
                    .with_parent_id(owner),
            )
            .unwrap();
    }
    for (switch, owner) in switch_owners.iter().copied().enumerate() {
        for nic in 0..NICS {
            let id = switch_port_id(switch, nic);
            builder
                .add_vertex(
                    id,
                    VertexAttrs::new(NodeType::LeafPort, format!("oracle-switch-{switch}.p{nic}"))
                        .with_parent_id(owner),
                )
                .unwrap();
        }
        let id = crossbar_id(switch);
        builder
            .add_vertex(
                id,
                VertexAttrs::new(
                    NodeType::CrossbarPort,
                    format!("oracle-switch-{switch}#crossbar"),
                )
                .with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();

    for switch in 0..SWITCHES {
        for nic in 0..NICS {
            let port = switch_port_id(switch, nic);
            let crossbar = crossbar_id(switch);
            // Switch-internal hub incidence is logical forwarding, never a
            // physical cable (GraphIR v4+ relation contract).
            builder
                .add_forwarding_edge(
                    EdgeId::from_vertices(port, crossbar, 0),
                    port,
                    crossbar,
                    switch_owners[switch],
                )
                .unwrap();
            if attached(mask, nic, switch) {
                let compute_nic = nic_id(nic);
                let mut attrs = EdgeAttrs::new(format!("oracle-cable-{nic}-{switch}"), 0, 100);
                if let Some((changed_nic, changed_switch, status)) = changed_cable {
                    if (nic, switch) == (changed_nic, changed_switch) {
                        attrs = attrs.with_status(status);
                    }
                }
                builder
                    .add_edge(
                        EdgeId::from_vertices(compute_nic, port, 0),
                        compute_nic,
                        port,
                        attrs,
                    )
                    .unwrap();
            }
        }
    }
    builder.finish().unwrap();
    (directory, FabricGraph::open(output).unwrap())
}

#[test]
fn all_three_nic_three_switch_incidence_masks_match_independent_n_minus_1_oracle() {
    // Each pair shares one switch, yet all three have no common switch.
    let pairwise_triangle = 0b110_101_011;
    assert!(!expected_fabric_n_minus_1(pairwise_triangle));
    assert!((0..SWITCHES)
        .all(|switch| { !(0..NICS).all(|nic| attached(pairwise_triangle, nic, switch)) }));

    // Host 1 is multi-homed, but a required NIC cannot forward between
    // switch 0 and switch 1 on behalf of hosts 0 and 2.
    let terminal_bridge = 0b010_011_001;
    assert!(!expected_fabric_n_minus_1(terminal_bridge));

    let mut passing = 0;
    let mut failing = 0;
    for mask in 0..(1 << INCIDENCE_BITS) {
        let (_directory, graph) = build_case(
            mask,
            ReachabilityScopeContract::Domains(vec![ReachabilityDomain::new(
                (0..NICS).map(nic_id).collect(),
            )]),
        );
        let result = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
        let expected = expected_fabric_n_minus_1(mask);
        assert_eq!(result.passed, expected, "mask={mask:09b}: {result:?}");
        if mask == pairwise_triangle {
            assert!(!result.passed, "pairwise triangle: {result:?}");
        }
        if mask == terminal_bridge {
            assert!(!result.passed, "terminal bridge: {result:?}");
        }
        if expected {
            passing += 1;
        } else {
            failing += 1;
        }
    }
    assert_eq!((passing, failing), (22, 490));
}

#[test]
fn global_scope_matches_all_authored_fabric_incidence_masks() {
    let mut passing = 0;
    let mut failing = 0;
    for mask in 0..(1 << INCIDENCE_BITS) {
        let (_directory, graph) = build_case(mask, ReachabilityScopeContract::Global);
        let scope = graph.reachability_scope().unwrap();
        assert!(scope.is_global());
        assert_eq!(scope.domain(0).unwrap().len(), NICS);
        let result = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
        let expected = expected_fabric_n_minus_1(mask);
        assert_eq!(
            result.passed, expected,
            "global mask={mask:09b}: {result:?}"
        );
        if expected {
            passing += 1;
        } else {
            failing += 1;
        }
    }
    assert_eq!((passing, failing), (22, 490));
}

#[test]
fn two_nic_domain_and_singleton_match_independent_switch_removal_oracle() {
    let mut passing = 0;
    for mask in 0..(1 << INCIDENCE_BITS) {
        let (_directory, graph) = build_case(
            mask,
            ReachabilityScopeContract::Domains(vec![
                ReachabilityDomain::new(vec![nic_id(0), nic_id(1)]),
                ReachabilityDomain::new(vec![nic_id(2)]),
            ]),
        );
        let expected = (0..SWITCHES).all(|removed| {
            (0..SWITCHES).any(|switch| {
                switch != removed && attached(mask, 0, switch) && attached(mask, 1, switch)
            })
        });
        let result = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
        assert_eq!(
            result.passed, expected,
            "domain mask={mask:09b}: {result:?}"
        );
        passing += usize::from(expected);
    }
    assert!(passing > 0 && passing < 512);
}

#[test]
fn failed_and_maintenance_strands_cannot_satisfy_switch_removal() {
    // Two full switch stars give every pair two independent switch paths.
    // One unusable attachment makes removing the other switch disconnect NIC 0.
    let mask = 0b011_011_011;
    for status in [StrandStatus::Failed, StrandStatus::Maintenance] {
        let (_directory, graph) = build_case_with_status(
            mask,
            ReachabilityScopeContract::Global,
            Some((0, 0, status)),
        );
        let raw = NMinus1Resilience.check(&GraphContext { graph: &graph });
        assert!(
            raw.passed,
            "raw GraphIR check remains a separate diagnostic"
        );
        let fabric = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
        assert!(!fabric.passed, "status={status:?}: {fabric:?}");
        assert_eq!(fabric.details.as_ref().unwrap()["failed_switches"], 1);
    }
}

#[test]
fn degraded_strand_remains_usable_for_switch_removal() {
    let mask = 0b011_011_011;
    let (_directory, graph) = build_case_with_status(
        mask,
        ReachabilityScopeContract::Global,
        Some((0, 0, StrandStatus::Degraded)),
    );
    let result = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
    assert!(result.passed, "Degraded is usable: {result:?}");
}

#[derive(Clone, Copy, Debug)]
enum ForbiddenTransit {
    Host,
    Gpu,
    NvSwitch,
}

fn build_forbidden_transit_case(
    kind: ForbiddenTransit,
    direct_nic_link: bool,
) -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("forbidden-transit.graph");
    // GraphIR v4+ admits a forwarding hub only as same-owner logical
    // forwarding under a Switch, Compute, or NVSwitch owner, and no physical
    // cable may terminate on a hub. Host and NVSwitch transit therefore use
    // owner-local ports joined by an owner-local hub. A GPU cannot own a hub,
    // so GPU transit is the strongest representable form: one GPU-owned port
    // that both NICs are physically cabled to.
    let transit_hub = !matches!(kind, ForbiddenTransit::Gpu);
    let transit_port_paths: &[&str] = if transit_hub {
        &["transit.p0", "transit.p1"]
    } else {
        &["transit.p0"]
    };
    let transit_vertices = transit_port_paths.len() + usize::from(transit_hub);
    let transit_edges = if transit_hub { 4 } else { 2 };
    let mut builder = GraphBuilder::new(
        &output,
        TopologyMetadata {
            name: format!("forbidden-{kind:?}-transit"),
            num_vertices: (5 + transit_vertices) as u64,
            estimated_edges: 4 + transit_edges + u64::from(direct_nic_link),
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("forbidden-root");
    let host = HierarchyNodeId::from_stable_name("forbidden-host");
    let switch = HierarchyNodeId::from_stable_name("forbidden-switch");
    let transit = HierarchyNodeId::from_stable_name("forbidden-transit");
    let transit_kind = match kind {
        ForbiddenTransit::Host => HierarchyKind::Compute,
        ForbiddenTransit::Gpu => HierarchyKind::Gpu,
        ForbiddenTransit::NvSwitch => HierarchyKind::NvSwitch,
    };
    let transit_port_type = match kind {
        ForbiddenTransit::NvSwitch => NodeType::NvSwitchPort,
        ForbiddenTransit::Host | ForbiddenTransit::Gpu => NodeType::GenericPort,
    };
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "root"),
                HierarchyNodeSpec::new(host, Some(root), HierarchyKind::Compute, 0, 1, "host"),
                HierarchyNodeSpec::new(switch, Some(root), HierarchyKind::Switch, 1, 2, "switch")
                    .with_switch_tier(leaf_tier()),
                HierarchyNodeSpec::new(transit, Some(root), transit_kind, 2, 3, "transit"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();

    let vertex = |path: &str| VertexId::from_path(path);
    for (path, node_type, owner) in [
        ("host.nic0", NodeType::ComputeNic, host),
        ("host.nic1", NodeType::ComputeNic, host),
        ("switch.p0", NodeType::LeafPort, switch),
        ("switch.p1", NodeType::LeafPort, switch),
        ("switch#crossbar", NodeType::CrossbarPort, switch),
    ] {
        builder
            .add_vertex(
                vertex(path),
                VertexAttrs::new(node_type, path).with_parent_id(owner),
            )
            .unwrap();
    }
    for path in transit_port_paths {
        builder
            .add_vertex(
                vertex(path),
                VertexAttrs::new(transit_port_type, *path).with_parent_id(transit),
            )
            .unwrap();
    }
    if transit_hub {
        builder
            .add_vertex(
                vertex("transit#crossbar"),
                VertexAttrs::new(NodeType::CrossbarPort, "transit#crossbar")
                    .with_parent_id(transit),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();

    let mut forwarding = vec![
        ("switch.p0", "switch#crossbar", switch),
        ("switch.p1", "switch#crossbar", switch),
    ];
    let mut cables = vec![("host.nic0", "switch.p0"), ("host.nic1", "switch.p1")];
    if transit_hub {
        forwarding.extend([
            ("transit.p0", "transit#crossbar", transit),
            ("transit.p1", "transit#crossbar", transit),
        ]);
        cables.extend([("host.nic0", "transit.p0"), ("transit.p1", "host.nic1")]);
    } else {
        cables.extend([("host.nic0", "transit.p0"), ("transit.p0", "host.nic1")]);
    }
    if direct_nic_link {
        cables.push(("host.nic0", "host.nic1"));
    }
    for (port, hub, owner) in forwarding {
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(vertex(port), vertex(hub), 0),
                vertex(port),
                vertex(hub),
                owner,
            )
            .unwrap();
    }
    for (left, right) in cables {
        builder
            .add_edge(
                EdgeId::from_vertices(vertex(left), vertex(right), 0),
                vertex(left),
                vertex(right),
                EdgeAttrs::new(format!("{left}--{right}"), 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (directory, FabricGraph::open(output).unwrap())
}

#[test]
fn switch_removal_cannot_use_host_gpu_or_nvswitch_transit() {
    for kind in [
        ForbiddenTransit::Host,
        ForbiddenTransit::Gpu,
        ForbiddenTransit::NvSwitch,
    ] {
        let (_directory, graph) = build_forbidden_transit_case(kind, false);
        let raw = NMinus1Resilience.check(&GraphContext { graph: &graph });
        assert!(raw.passed, "raw {kind:?} control: {raw:?}");
        // One host owns both NICs, so per device there is no other device to reach and the
        // default check passes vacuously; the transit rule is a per-NIC property.
        let device = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
        assert!(device.passed, "per-device {kind:?}: {device:?}");
        let fabric = FabricOnlyNMinus1PerNicResilience.check(&GraphContext { graph: &graph });
        assert!(!fabric.passed, "fabric {kind:?} control: {fabric:?}");
        assert_eq!(fabric.details.as_ref().unwrap()["failed_switches"], 1);
    }
}

#[test]
fn direct_nic_cable_can_preserve_reachability_after_switch_removal() {
    let (_directory, graph) = build_forbidden_transit_case(ForbiddenTransit::Host, true);
    let result = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
    assert!(
        result.passed,
        "direct NIC cable is a valid terminal path: {result:?}"
    );
}

fn build_diagnostic_panel_hub() -> (tempfile::TempDir, FabricGraph) {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("diagnostic-panel-hub.graph");
    let mut builder = GraphBuilder::new(
        &output,
        TopologyMetadata {
            name: "diagnostic-panel-hub".into(),
            num_vertices: 4,
            estimated_edges: 3,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("hub-root");
    let panel = HierarchyNodeId::from_stable_name("hub-panel");
    let hosts = std::array::from_fn::<_, 3, _>(|index| {
        HierarchyNodeId::from_stable_name(&format!("hub-host-{index}"))
    });
    let mut hierarchy = vec![
        HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "hub-root"),
        HierarchyNodeSpec::new(
            panel,
            Some(root),
            HierarchyKind::PatchPanel,
            0,
            1,
            "hub-panel",
        ),
    ];
    for (index, owner) in hosts.iter().copied().enumerate() {
        hierarchy.push(HierarchyNodeSpec::new(
            owner,
            Some(root),
            HierarchyKind::Compute,
            index as u32 + 1,
            index as u32 + 2,
            format!("hub-host-{index}"),
        ));
    }
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .unwrap();
    let panel_port = VertexId::from_path("hub-panel.p0");
    builder
        .add_vertex(
            panel_port,
            VertexAttrs::new(NodeType::PatchPanelPort, "hub-panel.p0").with_parent_id(panel),
        )
        .unwrap();
    for (index, owner) in hosts.iter().copied().enumerate() {
        let nic = VertexId::from_path(&format!("hub-host-{index}.nic0"));
        builder
            .add_vertex(
                nic,
                VertexAttrs::new(NodeType::ComputeNic, format!("hub-host-{index}.nic0"))
                    .with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for index in 0..3 {
        let nic = VertexId::from_path(&format!("hub-host-{index}.nic0"));
        builder
            .add_edge(
                EdgeId::from_vertices(nic, panel_port, 0),
                nic,
                panel_port,
                EdgeAttrs::new(format!("hub-cable-{index}"), 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (directory, FabricGraph::open(output).unwrap())
}

#[test]
fn diagnostic_panel_port_cannot_be_a_three_nic_hub() {
    let (_directory, graph) = build_diagnostic_panel_hub();
    let raw = NMinus1Resilience.check(&GraphContext { graph: &graph });
    assert!(
        raw.passed,
        "raw graph demonstrates the pre-existing gap: {raw:?}"
    );
    let result = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
    assert!(!result.passed, "diagnostic panel hub: {result:?}");
    assert!(result
        .message
        .contains("more than two distinct usable fabric peers"));
}

#[test]
fn direct_nic_only_graph_reports_switch_removal_as_vacuous() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("direct-nic.graph");
    let mut builder = GraphBuilder::new(
        &output,
        TopologyMetadata {
            name: "direct-nic-only".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("direct-root");
    let host = HierarchyNodeId::from_stable_name("direct-host");
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "direct-root"),
                HierarchyNodeSpec::new(
                    host,
                    Some(root),
                    HierarchyKind::Compute,
                    0,
                    1,
                    "direct-host",
                ),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    let left = VertexId::from_path("direct-host.nic0");
    let right = VertexId::from_path("direct-host.nic1");
    for (id, label) in [(left, "direct-host.nic0"), (right, "direct-host.nic1")] {
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::ComputeNic, label).with_parent_id(host),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(left, right, 0),
            left,
            right,
            EdgeAttrs::new("direct-nic-cable", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(output).unwrap();
    let result = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &graph });
    assert!(result.passed, "{result:?}");
    assert_eq!(result.details.as_ref().unwrap()["switches_tested"], 0);
    assert_eq!(result.details.as_ref().unwrap()["vacuous"], true);
    assert_eq!(
        result.details.as_ref().unwrap()["physical_panel_occupancy_assessed"],
        false
    );
}
