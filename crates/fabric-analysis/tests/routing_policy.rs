//! Valley-free routing (RT-ARCH-772, RT-ARCH-751's XIAO retest rules), on
//! the two-board-leaf fixture in `support/two_board_leaf.rs`.

use fabric_analysis::{
    trace_between_with_routing, ExactTerminalPathBound, FailureSimulator, LongestTerminalPath,
    RoutingError, RoutingPolicy, RoutingView, TraceEndpoint, TraceError,
};
use fabric_graph::{FabricGraph, FailureSet, NodeType, SwitchTierRole, Tier};

#[path = "support/two_board_leaf.rs"]
mod two_board_leaf;
use two_board_leaf::{build, node, Options, BOARDS, LEAVES};

fn index(graph: &FabricGraph, path: &str) -> u32 {
    graph
        .vertex_by_path(path)
        .unwrap_or_else(|| panic!("missing vertex {path}"))
        .index()
}

fn trace(
    graph: &FabricGraph,
    policy: RoutingPolicy,
    from: &str,
    to: &str,
    failed: &FailureSet,
) -> Result<Vec<String>, TraceError> {
    let view = RoutingView::new(graph, policy).unwrap();
    trace_between_with_routing(
        &view,
        TraceEndpoint::Path(from),
        TraceEndpoint::Path(to),
        failed,
    )
    .map(|trace| {
        trace
            .segments
            .iter()
            .map(|segment| segment.to.path.clone())
            .collect()
    })
}

fn nics(graph: &FabricGraph) -> Vec<u32> {
    (0..graph.num_vertices() as u32)
        .filter(|&v| graph.vertex(v).unwrap().node_type() == NodeType::ComputeNic)
        .collect()
}

/// Unordered NIC pairs `a`, `b` with `b` reachable from `a` (per-source).
fn reachable_pairs(view: &RoutingView<'_>, failed: &FailureSet) -> usize {
    let nics = nics(view.graph());
    let mut pairs = 0;
    for (i, &a) in nics.iter().enumerate() {
        let reached = view.reachable_from(a, failed);
        pairs += nics[i + 1..]
            .iter()
            .filter(|&&b| reached.contains(b))
            .count();
    }
    pairs
}

#[test]
fn valley_free_trace_refuses_the_peer_leaf_valley() {
    let fixture = build(Options::default());
    let graph = &fixture.graph;
    let failed = graph.fail_cable_by_name("L0.link").unwrap();
    let from = node("L0", "h0", 0);
    let to = node("L0", "h1", 0);

    let any = trace(graph, RoutingPolicy::Any, &from, &to, &failed).unwrap();
    for hop in ["S0/p0", "L1.h0/link", "L1.h1/link", "S1/p0"] {
        assert!(any.iter().any(|v| v == hop), "valley via {hop}: {any:?}");
    }
    assert!(matches!(
        trace(graph, RoutingPolicy::ValleyFree, &from, &to, &failed),
        Err(TraceError::NoPath { .. })
    ));
}

#[test]
fn same_tier_link_between_switches_keeps_the_phase() {
    let fixture = build(Options::default());
    let view = RoutingView::new(&fixture.graph, RoutingPolicy::ValleyFree).unwrap();
    // 9 NICs: all 36 pairs, including the host with every h1 node (down
    // through h0 and across the same-tier link).
    assert_eq!(reachable_pairs(&view, &FailureSet::new()), 36);
    let host = index(&fixture.graph, "host.nic0");
    let reached = view.reachable_from(host, &FailureSet::new());
    for leaf in LEAVES {
        for k in 0..2 {
            assert!(reached.contains(index(&fixture.graph, &node(leaf, "h1", k))));
        }
    }
    // The healthy intra-leaf trace crosses the link rather than a spine.
    let path = trace(
        &fixture.graph,
        RoutingPolicy::ValleyFree,
        &node("L0", "h0", 0),
        &node("L0", "h1", 0),
        &FailureSet::new(),
    )
    .unwrap();
    assert!(path.iter().any(|v| v == "L0.h1/link"), "{path:?}");
    assert!(!path.iter().any(|v| v.starts_with('S')), "{path:?}");
}

#[test]
fn endpoint_first_hop_counts_as_up() {
    let fixture = build(Options::default());
    let view = RoutingView::new(&fixture.graph, RoutingPolicy::ValleyFree).unwrap();
    let host = index(&fixture.graph, "host.nic0");
    let reached = view.reachable_from(host, &FailureSet::new());
    for leaf in LEAVES {
        for board in BOARDS {
            for k in 0..2 {
                assert!(
                    reached.contains(index(&fixture.graph, &node(leaf, board, k))),
                    "host reaches {}",
                    node(leaf, board, k)
                );
            }
        }
    }
}

#[test]
fn unranked_switch_tier_is_rejected_under_valley_free() {
    let fixture = build(Options {
        host: false,
        leaf_role: SwitchTierRole::Generic,
        ..Options::default()
    });
    match RoutingView::new(&fixture.graph, RoutingPolicy::ValleyFree) {
        Err(RoutingError::UnrankedTier { tier }) => assert_eq!(tier, "processor"),
        Err(other) => panic!("unexpected error {other}"),
        Ok(_) => panic!("a Generic tier must not be ranked"),
    }
    let view = RoutingView::new(&fixture.graph, RoutingPolicy::Any).unwrap();
    assert_eq!(reachable_pairs(&view, &FailureSet::new()), 28);
}

#[test]
fn any_policy_matches_unrestricted_search() {
    let fixture = build(Options::default());
    let view = RoutingView::new(&fixture.graph, RoutingPolicy::Any).unwrap();
    let failed = fixture.graph.fail_cable_by_name("L0.link").unwrap();
    assert_eq!(reachable_pairs(&view, &failed), 36);
}

fn simulator(graph: &FabricGraph, policy: RoutingPolicy) -> FailureSimulator<'_> {
    FailureSimulator::with_routing(graph, policy).unwrap()
}

#[test]
fn failing_an_internal_link_loses_its_pairs_under_valley_free() {
    let fixture = build(Options::default());
    let graph = &fixture.graph;
    let failed = graph.fail_cable_by_name("L0.link").unwrap();
    // 2 x 2 node pairs between L0's boards, plus the host with L0.h1's two
    // nodes (the Pico analog: 16 node pairs and 4 host pairs).
    assert_eq!(
        simulator(graph, RoutingPolicy::ValleyFree)
            .lost_required_pairs(&failed)
            .unwrap(),
        6
    );
    assert_eq!(
        simulator(graph, RoutingPolicy::Any)
            .lost_required_pairs(&failed)
            .unwrap(),
        0
    );
}

#[test]
fn find_critical_lists_both_ports_of_every_internal_link() {
    let fixture = build(Options::default());
    let graph = &fixture.graph;
    let critical = |policy| {
        simulator(graph, policy)
            .find_critical_vertices_by_required_pairs(Some(Tier::Leaf))
            .unwrap()
            .into_iter()
            .map(|c| {
                (
                    graph.vertex(c.vertex).unwrap().path().to_string(),
                    c.lost_required_pairs,
                )
            })
            .collect::<Vec<_>>()
    };
    let valley_free = critical(RoutingPolicy::ValleyFree);
    for leaf in LEAVES {
        for board in BOARDS {
            let port = format!("{leaf}.{board}/link");
            assert!(
                valley_free.contains(&(port.clone(), 6)),
                "{port} at 6 pairs: {valley_free:?}"
            );
        }
    }
    let any = critical(RoutingPolicy::Any);
    assert!(
        !any.iter().any(|(path, _)| path.ends_with("/link")),
        "{any:?}"
    );
}

#[test]
fn spine_attached_endpoint_loses_a_leaf_through_one_spine_port() {
    let fixture = build(Options::default());
    let graph = &fixture.graph;
    let failed = graph.fail_vertices([graph.vertex_by_path("S0/p1").unwrap().id()]);
    // The host reaches L1 only down through S0's L1-facing port: its four
    // pairs with L1's nodes are lost, and nothing else.
    assert_eq!(
        simulator(graph, RoutingPolicy::ValleyFree)
            .lost_required_pairs(&failed)
            .unwrap(),
        4
    );
    assert_eq!(
        simulator(graph, RoutingPolicy::Any)
            .lost_required_pairs(&failed)
            .unwrap(),
        0
    );
}

#[test]
fn valley_free_reachability_is_not_transitive() {
    let fixture = build(Options::default());
    let graph = &fixture.graph;
    let view = RoutingView::new(graph, RoutingPolicy::ValleyFree).unwrap();
    let failed = graph.fail_cable_by_name("L0.link").unwrap();
    let a = index(graph, &node("L0", "h0", 0));
    let b = index(graph, &node("L1", "h0", 0));
    let c = index(graph, &node("L0", "h1", 0));
    assert!(view.reachable_from(a, &failed).contains(b));
    assert!(view.reachable_from(b, &failed).contains(c));
    assert!(!view.reachable_from(a, &failed).contains(c));
    // Required-pair counts therefore come from per-source searches: 36 - 6.
    let simulator = simulator(graph, RoutingPolicy::ValleyFree);
    assert_eq!(simulator.required_pair_counts(&failed).unwrap(), (30, 36));
}

#[test]
fn valley_free_hop_bound_measures_only_routable_paths() {
    let fixture = build(Options {
        l0_link: false,
        ..Options::default()
    });
    let graph = &fixture.graph;
    let a = index(graph, &node("L0", "h0", 0));
    let c = index(graph, &node("L0", "h1", 0));
    let any = RoutingView::new(graph, RoutingPolicy::Any).unwrap();
    assert!(
        matches!(
            any.terminal_path_bound(&[a, c], 40),
            ExactTerminalPathBound::Within { .. } | ExactTerminalPathBound::WithinBound { .. }
        ),
        "{:?}",
        any.terminal_path_bound(&[a, c], 40)
    );
    let valley_free = RoutingView::new(graph, RoutingPolicy::ValleyFree).unwrap();
    assert_eq!(
        valley_free.terminal_path_bound(&[a, c], 40),
        ExactTerminalPathBound::Unreachable { endpoints: (a, c) }
    );

    // On the healthy fixture both policies measure the exact longest required
    // shortest path; valley-free paths are never shorter.
    let healthy = build(Options::default());
    let nics = nics(&healthy.graph);
    let longest = |policy| {
        RoutingView::new(&healthy.graph, policy)
            .unwrap()
            .longest_terminal_path(&nics)
    };
    // A node to a node on the other board of another leaf: NIC, port,
    // crossbar, uplink, spine port, crossbar, spine port, uplink, crossbar,
    // link, link, crossbar, port, NIC = 13 hops, under either policy.
    assert!(
        matches!(
            longest(RoutingPolicy::Any),
            LongestTerminalPath::Longest { hops: 13, .. }
        ),
        "{:?}",
        longest(RoutingPolicy::Any)
    );
    assert!(
        matches!(
            longest(RoutingPolicy::ValleyFree),
            LongestTerminalPath::Longest { hops: 13, .. }
        ),
        "{:?}",
        longest(RoutingPolicy::ValleyFree)
    );
}

/// RT-ARCH-1029: the valley-free rule as a summary over (vertex, phase, last rank) states, closed
/// by the min-plus closure with the tie key (hops, then the hop keys from the source end), gives
/// the path of `RoutingView::shortest_path` between every pair of vertices of the fixture: the
/// same edges, in the same order, ties included.
#[test]
fn the_state_summary_closure_equals_the_flat_valley_free_path() {
    use fabric_analysis::path_summary::{EdgeKey, IdOrder, Segment};
    use fabric_analysis::valley_free_summary::{least_path, step_matrix, Hop};
    for options in [
        Options::default(),
        Options {
            host: false,
            l0_link: false,
            ..Options::default()
        },
    ] {
        let fixture = build(options);
        let graph = &fixture.graph;
        let view = RoutingView::new(graph, RoutingPolicy::ValleyFree).unwrap();
        let classes = view.vertex_classes();
        let hops: Vec<Hop> = view
            .ranked_hops()
            .into_iter()
            .map(|(from, to, edge, key)| Hop {
                from: from as usize,
                to: to as usize,
                class: edge,
                key: EdgeKey(key),
                reversed: false,
            })
            .collect();
        let steps = step_matrix(&classes, &hops, &IdOrder);
        let closure = steps.closure(&IdOrder);
        let (mut pairs, mut routed) = (0, 0);
        for source in 0..graph.num_vertices() as u32 {
            for target in 0..graph.num_vertices() as u32 {
                if source == target {
                    continue;
                }
                pairs += 1;
                let flat = view
                    .shortest_path(source, target, &FailureSet::new())
                    .map(|path| path.iter().map(|&(_, _, edge)| edge).collect::<Vec<_>>());
                let term = least_path(
                    &classes,
                    &hops,
                    &closure,
                    source as usize,
                    target as usize,
                    &IdOrder,
                )
                .map(|entry| {
                    entry
                        .witness
                        .unfold()
                        .map(|segment| match segment {
                            Segment::Own { class, .. } => class,
                            other => panic!("a flat term has only own edges, got {other:?}"),
                        })
                        .collect::<Vec<_>>()
                });
                assert_eq!(
                    term,
                    flat,
                    "{} -> {}",
                    graph.vertex(source).unwrap().path(),
                    graph.vertex(target).unwrap().path()
                );
                routed += usize::from(flat.is_some());
            }
        }
        assert!(routed > 0 && routed < pairs, "{routed} of {pairs} pairs");
    }
}

#[test]
fn historical_trace_rows_choose_the_same_order_and_cable_cuts() {
    for options in [
        Options::default(),
        Options {
            host: false,
            l0_link: false,
            ..Options::default()
        },
    ] {
        let fixture = build(options);
        let graph = &fixture.graph;
        let columns =
            fabric_graph::GraphColumns::admit_trace_artifact(graph.artifact_dir()).unwrap();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let full = RoutingView::new(graph, policy).unwrap();
            let historical = RoutingView::for_trace(&columns, policy).unwrap();
            let mut cuts = vec![(FailureSet::new(), FailureSet::new())];
            cuts.extend(graph.cable_names().into_iter().map(|cable| {
                (
                    graph.fail_connection_by_name(&cable).unwrap(),
                    columns.fail_connection_by_name(&cable).unwrap(),
                )
            }));
            for (failed, archived) in cuts {
                for source in 0..graph.num_vertices() as u32 {
                    for target in 0..graph.num_vertices() as u32 {
                        assert_eq!(
                            historical.shortest_path(source, target, &archived),
                            full.shortest_path(source, target, &failed),
                            "{policy:?} {source} to {target}"
                        );
                    }
                }
            }
        }
    }
}
