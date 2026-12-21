//! Exhaustive, authored-incidence oracle for required fabric reachability.
//!
//! Each mask independently selects the nine physical NIC-to-switch cables.
//! Every switch owns three separate ports and one internal crossbar, so two
//! NICs can communicate through a switch exactly when both attach to it.

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract,
    SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_validate::graph::FabricOnlyReachability;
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
fn expected_fabric_reachability(mask: u16) -> bool {
    (0..NICS).all(|left| {
        (left + 1..NICS).all(|right| {
            (0..SWITCHES)
                .any(|switch| attached(mask, left, switch) && attached(mask, right, switch))
        })
    })
}

fn build_case(mask: u16, scope: ReachabilityScopeContract) -> (tempfile::TempDir, FabricGraph) {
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
                builder
                    .add_edge(
                        EdgeId::from_vertices(compute_nic, port, 0),
                        compute_nic,
                        port,
                        EdgeAttrs::new(format!("oracle-cable-{nic}-{switch}"), 0, 100),
                    )
                    .unwrap();
            }
        }
    }
    builder.finish().unwrap();
    (directory, FabricGraph::open(output).unwrap())
}

#[test]
fn all_three_nic_three_switch_incidence_masks_match_independent_fabric_oracle() {
    // Each pair shares one switch, yet all three have no common switch.
    let pairwise_triangle = 0b110_101_011;
    assert!(expected_fabric_reachability(pairwise_triangle));
    assert!((0..SWITCHES)
        .all(|switch| { !(0..NICS).all(|nic| attached(pairwise_triangle, nic, switch)) }));

    // Host 1 is multi-homed, but a required NIC cannot forward between
    // switch 0 and switch 1 on behalf of hosts 0 and 2.
    let terminal_bridge = 0b010_011_001;
    assert!(!expected_fabric_reachability(terminal_bridge));

    let mut passing = 0;
    let mut failing = 0;
    for mask in 0..(1 << INCIDENCE_BITS) {
        let (_directory, graph) = build_case(
            mask,
            ReachabilityScopeContract::Domains(vec![ReachabilityDomain::new(
                (0..NICS).map(nic_id).collect(),
            )]),
        );
        let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
        let expected = expected_fabric_reachability(mask);
        assert_eq!(result.passed, expected, "mask={mask:09b}: {result:?}");
        if mask == pairwise_triangle {
            assert!(result.passed, "pairwise triangle: {result:?}");
        }
        if mask == terminal_bridge {
            assert!(!result.passed, "terminal bridge: {result:?}");
        }
        if expected {
            passing += 1;
        } else {
            failing += 1;
            assert_eq!(result.severity, CheckSeverity::Error, "mask={mask:09b}");
        }
    }
    assert_eq!((passing, failing), (175, 337));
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
        let result = FabricOnlyReachability.check(&GraphContext { graph: &graph });
        let expected = expected_fabric_reachability(mask);
        assert_eq!(
            result.passed, expected,
            "global mask={mask:09b}: {result:?}"
        );
        if expected {
            passing += 1;
        } else {
            failing += 1;
            assert_eq!(result.severity, CheckSeverity::Error, "mask={mask:09b}");
        }
    }
    assert_eq!((passing, failing), (175, 337));
}
