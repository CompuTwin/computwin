//! CLI failure output must distinguish GraphIR diagnostics from physical cable cuts.

use std::process::{Command, Output};

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec,
    NodeType, ReachabilityDomain, ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole,
    TopologyMetadata, VertexAttrs, VertexId,
};

fn graph_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let owner = HierarchyNodeId::from_stable_name("test-switch");
    let a = VertexId::from_path("test-switch.a");
    let b = VertexId::from_path("test-switch.b");
    let crossbar = VertexId::from_path("test-switch.internal");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "failure-cli-semantics".into(),
            num_vertices: 3,
            estimated_edges: 2,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                owner,
                None,
                HierarchyKind::Switch,
                0,
                0,
                "test-switch",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (id, node_type, path) in [
        (a, NodeType::GenericPort, "test-switch.a"),
        (b, NodeType::GenericPort, "test-switch.b"),
        (crossbar, NodeType::CrossbarPort, "test-switch.internal"),
    ] {
        builder
            .add_vertex(id, VertexAttrs::new(node_type, path).with_parent_id(owner))
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(a, b, 0),
            a,
            b,
            EdgeAttrs::new("logical-real-cable", 0, 100)
                .with_segment_cable_names(vec!["public-real-cable".into()]),
        )
        .unwrap();
    builder
        .add_forwarding_edge(EdgeId::from_vertices(b, crossbar, 0), b, crossbar, owner)
        .unwrap();
    builder.finish().unwrap();
    dir
}

fn two_domain_graph_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let owner = HierarchyNodeId::from_stable_name("test-computes");
    let paths = ["compute.a0", "compute.a1", "compute.b0", "compute.b1"];
    let ids = paths.map(VertexId::from_path);
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "declared-domains".into(),
            num_vertices: 4,
            estimated_edges: 2,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                owner,
                None,
                HierarchyKind::Compute,
                0,
                0,
                "test-computes",
            )],
            ReachabilityScopeContract::Domains(vec![
                ReachabilityDomain::new(ids[..2].to_vec()),
                ReachabilityDomain::new(ids[2..].to_vec()),
            ]),
        )
        .unwrap();
    for (id, path) in ids.into_iter().zip(paths) {
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::ComputeNic, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (index, pair) in [[ids[0], ids[1]], [ids[2], ids[3]]].into_iter().enumerate() {
        builder
            .add_edge(
                EdgeId::from_vertices(pair[0], pair[1], 0),
                pair[0],
                pair[1],
                EdgeAttrs::new(format!("domain-{index}-cable"), 0, 100)
                    .with_segment_cable_names(vec![format!("domain-{index}-cable")]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    dir
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn cable_bridge_analysis_reports_cables() {
    let dir = graph_fixture();
    let path = dir.path().to_str().unwrap();
    let output = cli(&["analyze", path, "--bridges", "--articulation-points"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    // The cable is one unit; the forwarding edge is contracted away.
    assert!(
        stdout.contains("Cable bridges: 1 (fabric: 1, endpoint attachment: 0)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("    public-real-cable (fabric, 0 required pairs lost)"),
        "{stdout}"
    );
    assert!(!stdout.contains("GraphIR bridge edges"), "{stdout}");
    assert!(
        stdout.contains("GraphIR articulation vertices: 1"),
        "{stdout}"
    );
    assert!(
        stdout.contains("These are graph vertices (ports, internal crossbars and terminals included), not devices"),
        "{stdout}"
    );
    assert!(!stdout.contains("critical links"), "{stdout}");
    assert!(!stdout.contains("single points of failure"), "{stdout}");
}

#[test]
fn current_format_forwarding_has_no_cable_identity() {
    let dir = graph_fixture();
    let path = dir.path().to_str().unwrap();
    let output = cli(&[
        "simulate",
        path,
        "--fail-cable",
        "opaque-internal-forwarding",
    ]);
    assert!(
        !output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn real_cable_simulation_reports_global_graphir_impact() {
    let dir = graph_fixture();
    let path = dir.path().to_str().unwrap();
    let output = cli(&["-v", "simulate", path, "--fail-cable", "public-real-cable"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.starts_with("Failing cable(s) public-real-cable:\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Splits a previously connected GraphIR component: true"),
        "{stdout}"
    );
    assert!(stdout.contains("Lost graph-vertex pairs: 2"), "{stdout}");
}

#[test]
fn analyze_reachability_reports_required_in_domain_compute_peers() {
    let dir = two_domain_graph_fixture();
    let path = dir.path().to_str().unwrap();
    let output = cli(&["analyze", path, "--reachability"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Required compute reachability within declared domains:"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Fully reachable within domain: 4 (100.0%)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Avg required in-domain peer reachability: 100.0%"),
        "{stdout}"
    );
}

#[test]
fn trace_reports_each_cable_medium_instead_of_assuming_fiber() {
    let dir = tempfile::tempdir().unwrap();
    let owner = HierarchyNodeId::from_stable_name("copper-switch");
    let a = VertexId::from_path("copper-switch.a");
    let b = VertexId::from_path("copper-switch.b");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "copper-trace".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                owner,
                None,
                HierarchyKind::Switch,
                0,
                0,
                "copper-switch",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (id, path) in [(a, "copper-switch.a"), (b, "copper-switch.b")] {
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::GenericPort, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(a, b, 0),
            a,
            b,
            EdgeAttrs::new("copper-lead", 0, 30)
                .with_segment_cable_names(vec!["copper-lead".into()])
                .with_medium(fabric_graph::physical::CableMedium::Copper),
        )
        .unwrap();
    builder.finish().unwrap();

    let path = dir.path().to_str().unwrap();
    let output = cli(&[
        "trace",
        path,
        "--from",
        "copper-switch.a",
        "--to",
        "copper-switch.b",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Fiber trace"), "{stdout}");
    assert!(stdout.contains("medium=copper"), "{stdout}");
}

#[test]
fn cli_errors_lead_with_the_root_cause() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    let output = cli(&["trace", path, "--from", "a", "--to", "b"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let first = stderr.lines().next().unwrap_or_default();
    assert!(
        first.starts_with("Error: ") && first.contains("does not contain 'meta.json'"),
        "{stderr}"
    );
    // The wrapping context is still reported, after the cause.
    assert!(stderr.contains("Failed to open graph"), "{stderr}");
}

/// Two computes in one declared domain behind a leaf, which uplinks to a spine
/// with one unused port. Failing the spine crossbar strands only that unused
/// port; failing the leaf crossbar splits the required compute pair.
fn leaf_spine_with_unused_spine_port() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let leaf = HierarchyNodeId::from_stable_name("leaf");
    let spine = HierarchyNodeId::from_stable_name("spine");
    let computes = HierarchyNodeId::from_stable_name("computes");
    let v = VertexId::from_path;
    let vertices = [
        ("leaf.p0", NodeType::LeafPort, leaf),
        ("leaf.p1", NodeType::LeafPort, leaf),
        ("leaf.p2", NodeType::LeafPort, leaf),
        ("leaf#crossbar", NodeType::CrossbarPort, leaf),
        ("spine.p0", NodeType::SpinePort, spine),
        ("spine.p1", NodeType::SpinePort, spine),
        ("spine#crossbar", NodeType::CrossbarPort, spine),
        ("compute.c0", NodeType::ComputeNic, computes),
        ("compute.c1", NodeType::ComputeNic, computes),
    ];
    let cables = [
        ("compute.c0", "leaf.p0"),
        ("compute.c1", "leaf.p1"),
        ("leaf.p2", "spine.p0"),
    ];
    let forwarding = [
        ("leaf.p0", "leaf#crossbar", leaf),
        ("leaf.p1", "leaf#crossbar", leaf),
        ("leaf.p2", "leaf#crossbar", leaf),
        ("spine.p0", "spine#crossbar", spine),
        ("spine.p1", "spine#crossbar", spine),
    ];
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "required-pair-criticality".into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: (cables.len() + forwarding.len()) as u64,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                // Role-typed ports need a tiered owner (RT-ARCH-763).
                HierarchyNodeSpec::new(leaf, None, HierarchyKind::Switch, 0, 0, "leaf")
                    .with_switch_tier(Some(SwitchTierAssignment {
                        ordinal: 0,
                        role: SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    })),
                HierarchyNodeSpec::new(spine, None, HierarchyKind::Switch, 1, 1, "spine")
                    .with_switch_tier(Some(SwitchTierAssignment {
                        ordinal: 1,
                        role: SwitchTierRole::Spine,
                        name: "spine".into(),
                    })),
                HierarchyNodeSpec::new(computes, None, HierarchyKind::Compute, 2, 2, "computes"),
            ],
            ReachabilityScopeContract::Domains(vec![ReachabilityDomain::new(vec![
                v("compute.c0"),
                v("compute.c1"),
            ])]),
        )
        .unwrap();
    for (path, node_type, owner) in vertices {
        builder
            .add_vertex(
                v(path),
                VertexAttrs::new(node_type, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (a, b) in cables {
        let name = format!("{a}--{b}");
        builder
            .add_edge(
                EdgeId::from_vertices(v(a), v(b), 0),
                v(a),
                v(b),
                EdgeAttrs::new(name.clone(), 0, 100).with_segment_cable_names(vec![name]),
            )
            .unwrap();
    }
    for (a, b, owner) in forwarding {
        builder
            .add_forwarding_edge(EdgeId::from_vertices(v(a), v(b), 0), v(a), v(b), owner)
            .unwrap();
    }
    builder.finish().unwrap();
    dir
}

#[test]
fn find_critical_lists_only_failures_that_lose_required_compute_pairs() {
    let dir = leaf_spine_with_unused_spine_port();
    let path = dir.path().to_str().unwrap();

    let spine = cli(&["simulate", path, "--find-critical", "spine"]);
    assert!(
        spine.status.success(),
        "{}",
        String::from_utf8_lossy(&spine.stderr)
    );
    let stdout = String::from_utf8_lossy(&spine.stdout);
    assert!(!stdout.contains("spine#crossbar"), "{stdout}");
    assert!(stdout.contains(": 0 found"), "{stdout}");

    let leaf = cli(&["simulate", path, "--find-critical", "leaf"]);
    assert!(
        leaf.status.success(),
        "{}",
        String::from_utf8_lossy(&leaf.stderr)
    );
    let stdout = String::from_utf8_lossy(&leaf.stdout);
    assert!(
        stdout.contains(
            "leaf (switch crossbar: the whole switch) - required in-domain compute pairs lost: 1"
        ),
        "{stdout}"
    );
}

/// RT-ARCH-763: a NIC whose failure loses only its own pairs is endpoint
/// loss, not fabric criticality. It is counted, not listed.
#[test]
fn find_critical_compute_lists_no_endpoint_only_failures() {
    let dir = leaf_spine_with_unused_spine_port();
    let path = dir.path().to_str().unwrap();
    let compute = cli(&["simulate", path, "--find-critical", "compute"]);
    assert!(
        compute.status.success(),
        "{}",
        String::from_utf8_lossy(&compute.stderr)
    );
    let stdout = String::from_utf8_lossy(&compute.stdout);
    assert!(stdout.contains(": 0 found"), "{stdout}");
    assert!(!stdout.contains("compute.c0 -"), "{stdout}");
    assert!(!stdout.contains("compute.c1 -"), "{stdout}");
    assert!(
        stdout.contains("Vertices whose failure loses only pairs with the failed vertex itself: 2"),
        "{stdout}"
    );
}

/// RT-ARCH-763: cable and vertex failures report required in-domain compute
/// pairs between survivors, and a vertex failure reports the pairs lost with
/// the failed vertex itself apart from them. The raw graph metric stays.
#[test]
fn cable_and_vertex_failures_report_required_compute_pairs() {
    let dir = leaf_spine_with_unused_spine_port();
    let path = dir.path().to_str().unwrap();
    let simulate = |args: &[&str]| {
        let output = cli(&[&["simulate", path], args].concat());
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    };

    let cable = simulate(&["-v", "--fail-cable", "compute.c0--leaf.p0"]);
    assert!(
        cable.contains("Lost required in-domain pairs (routing: any): 1\n"),
        "{cable}"
    );
    assert!(cable.contains("Lost graph-vertex pairs:"), "{cable}");

    let nic = simulate(&["--fail-vertex", "compute.c0"]);
    assert!(
        nic.contains("Lost required in-domain pairs (routing: any): 0\n"),
        "{nic}"
    );
    assert!(
        nic.contains("Required pairs lost with the failed vertex: 1 ("),
        "{nic}"
    );

    let crossbar = simulate(&["--fail-vertex", "leaf#crossbar"]);
    assert!(
        crossbar.contains("Lost required in-domain pairs (routing: any): 1\n"),
        "{crossbar}"
    );
    assert!(
        crossbar.contains("Required pairs lost with the failed vertex: 0 ("),
        "{crossbar}"
    );
}

#[test]
fn trace_names_failed_cables_when_they_remove_every_path() {
    let dir = graph_fixture();
    let path = dir.path().to_str().unwrap();
    let output = cli(&[
        "trace",
        path,
        "--from",
        "test-switch.a",
        "--to",
        "test-switch.b",
        "--fail-cable",
        "public-real-cable",
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let first = stderr.lines().next().unwrap_or_default();
    assert!(first.contains("every path"), "{stderr}");
    assert!(first.contains("public-real-cable"), "{stderr}");
    assert!(!stderr.contains("(index "), "{stderr}");
}

#[path = "../../fabric-analysis/tests/support/two_board_leaf.rs"]
mod two_board_leaf;

/// RT-ARCH-772 / RT-ARCH-751: with leaf L0's internal cable failed, the only
/// remaining path between L0's two boards climbs again after descending into
/// the peer leaf (a valley). Valley-free routing refuses it.
#[test]
fn valley_free_trace_reports_no_path_through_a_peer_leaf() {
    let fixture = two_board_leaf::build(two_board_leaf::Options::default());
    let path = fixture.dir.path().to_str().unwrap();
    let from = two_board_leaf::node("L0", "h0", 0);
    let to = two_board_leaf::node("L0", "h1", 0);
    let trace = |routing: &str| {
        cli(&[
            "trace",
            path,
            "--from",
            &from,
            "--to",
            &to,
            "--fail-cable",
            "L0.link",
            "--routing",
            routing,
        ])
    };

    let output = trace("valley-free");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no valley-free path"), "{stderr}");

    let output = trace("any");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Routing: any path"), "{stdout}");
    assert!(stdout.contains("L1.h1/link"), "{stdout}");
}

/// RT-ARCH-772 / RT-ARCH-751: lost required pairs come from per-source
/// valley-free searches. Failing leaf L0's internal cable loses the 4 node
/// pairs between its boards and the host's 2 pairs with L0.h1's nodes.
#[test]
fn valley_free_simulate_counts_lost_required_pairs() {
    let fixture = two_board_leaf::build(two_board_leaf::Options::default());
    let path = fixture.dir.path().to_str().unwrap();
    let simulate = |routing: &str| {
        let output = cli(&[
            "simulate",
            path,
            "--fail-cable",
            "L0.link",
            "--routing",
            routing,
        ]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let stdout = simulate("valley-free");
    assert!(
        stdout.contains("Lost required in-domain pairs (routing: valley-free): 6\n"),
        "{stdout}"
    );
    let stdout = simulate("any");
    assert!(
        stdout.contains("Lost required in-domain pairs (routing: any): 0\n"),
        "{stdout}"
    );

    let output = cli(&[
        "analyze",
        path,
        "--reachability",
        "--routing",
        "valley-free",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Routing: valley-free (up/down over leaf/spine/core tiers)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Required in-domain pairs reachable: 36 of 36\n"),
        "{stdout}"
    );

    let output = cli(&[
        "simulate",
        path,
        "--find-critical",
        "leaf",
        "--routing",
        "valley-free",
        "--max-critical",
        "100",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("(routing: valley-free)"), "{stdout}");
    assert!(
        stdout.contains("L0.h0/link - required in-domain compute pairs lost: 6,"),
        "{stdout}"
    );
}

/// RT-ARCH-772: analyze --reachability reports the longest required
/// in-domain shortest path under the selected policy, or the pair the policy
/// cannot route.
#[test]
fn analyze_reachability_reports_longest_required_path_per_policy() {
    let analyze = |fixture: &two_board_leaf::Fixture, routing: &str| {
        let output = cli(&[
            "analyze",
            fixture.dir.path().to_str().unwrap(),
            "--reachability",
            "--routing",
            routing,
        ]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let healthy = two_board_leaf::build(two_board_leaf::Options::default());
    for routing in ["any", "valley-free"] {
        let stdout = analyze(&healthy, routing);
        let line = format!(
            "Longest required in-domain shortest path: 13 graph-edge hops (routing: {routing})\n"
        );
        assert!(stdout.contains(&line), "missing {line:?} in:\n{stdout}");
    }

    let split = two_board_leaf::build(two_board_leaf::Options {
        l0_link: false,
        ..two_board_leaf::Options::default()
    });
    let stdout = analyze(&split, "any");
    assert!(
        stdout.contains("graph-edge hops (routing: any)\n"),
        "{stdout}"
    );
    let stdout = analyze(&split, "valley-free");
    assert!(
        stdout.contains("Longest required in-domain shortest path: none, L0.h0.n0.nic0 cannot reach L0.h1.n0.nic0 (routing: valley-free)\n"),
        "{stdout}"
    );
}

/// Five compute NICs in a line `a - b - c - d - e`, with the declared domain
/// `[c, a, e]` and `c` added first, so the domain's first member is central.
fn central_first_member_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let owner = HierarchyNodeId::from_stable_name("test-computes");
    let id = |name: &str| VertexId::from_path(&format!("compute.{name}"));
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "central-first-member".into(),
            num_vertices: 5,
            estimated_edges: 4,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                owner,
                None,
                HierarchyKind::Compute,
                0,
                0,
                "test-computes",
            )],
            ReachabilityScopeContract::Domains(vec![
                ReachabilityDomain::new(vec![id("c"), id("a"), id("e")]),
                ReachabilityDomain::new(vec![id("b"), id("d")]),
            ]),
        )
        .unwrap();
    for name in ["c", "a", "e", "b", "d"] {
        builder
            .add_vertex(
                id(name),
                VertexAttrs::new(NodeType::ComputeNic, format!("compute.{name}"))
                    .with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (from, to) in [("a", "b"), ("b", "c"), ("c", "d"), ("d", "e")] {
        let cable = format!("cable-{from}-{to}");
        builder
            .add_edge(
                EdgeId::from_vertices(id(from), id(to), 0),
                id(from),
                id(to),
                EdgeAttrs::new(cable.clone(), 0, 100).with_segment_cable_names(vec![cable]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    dir
}

/// RT-ARCH-772 review blocker: analyze --reachability under the default
/// policy hung when a domain's first member was central, because the hop
/// bound search forgot the lower bound its Exceeded witness proved.
#[test]
fn analyze_reachability_finishes_when_first_domain_member_is_central() {
    let dir = central_first_member_fixture();
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["analyze", dir.path().to_str().unwrap(), "--reachability"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while child.try_wait().unwrap().is_none() {
        if std::time::Instant::now() > deadline {
            child.kill().unwrap();
            panic!("analyze --reachability did not finish within 60s");
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(
            "Longest required in-domain shortest path: 4 graph-edge hops (routing: any)\n"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("    between compute.a and compute.e\n"),
        "{stdout}"
    );
}

fn minimal_design() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v")
}

/// RT-ARCH-771: RUST_LOG selects the log filter, and stderr redirected to a
/// file carries no ANSI escape codes.
#[test]
fn rust_log_selects_the_filter_and_redirected_stderr_is_plain() {
    let run = |rust_log: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
        command.arg("validate").arg(minimal_design());
        command.env_remove("RUST_LOG");
        if let Some(filter) = rust_log {
            command.env("RUST_LOG", filter);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        output.stderr
    };
    let quiet = String::from_utf8(run(Some("warn"))).unwrap();
    assert!(
        !quiet.contains("INFO"),
        "RUST_LOG=warn printed INFO:\n{quiet}"
    );
    // RT-ARCH-808: the default filter is warn, so a command prints only its result;
    // RUST_LOG=info brings the log lines back.
    let default = run(None);
    assert!(
        !String::from_utf8_lossy(&default).contains("INFO"),
        "the default filter is warn"
    );
    let info = run(Some("info"));
    assert!(
        !info.contains(&0x1b),
        "redirected stderr has ANSI escapes:\n{}",
        String::from_utf8_lossy(&info)
    );
    assert!(
        String::from_utf8_lossy(&info).contains("INFO"),
        "RUST_LOG=info selects the info filter"
    );
}

/// RT-ARCH-808 findings 6 and 16: `--find-critical` with no value, or with a path where its
/// tier belongs, names the accepted tiers.
#[test]
fn find_critical_without_a_tier_lists_the_accepted_tiers() {
    let dir = graph_fixture();
    let path = dir.path().to_str().unwrap();
    for args in [
        vec!["simulate", path, "--find-critical"],
        vec!["simulate", "--find-critical", "."],
        vec!["simulate", path, "--find-critical", "."],
    ] {
        let output = cli(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        for tier in ["compute", "leaf", "spine", "core"] {
            assert!(stderr.contains(tier), "{args:?}: {stderr}");
        }
        assert!(!stderr.contains("Specify a graph path"), "{stderr}");
    }
}

/// RT-ARCH-771: usage and version name the product command whatever the
/// executable is called (the packaged CLI runs as computwin-core).
#[cfg(unix)]
#[test]
fn usage_names_the_product_command_under_any_executable_name() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("computwin-core");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_computwin"), &link).unwrap();
    let help = Command::new(&link).arg("--help").output().unwrap();
    assert!(help.status.success());
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("Usage: computwin "), "{help}");
    assert!(!help.contains("computwin-core"), "{help}");
    let usage = Command::new(&link)
        .args(["simulate", "--bogus"])
        .output()
        .unwrap();
    let usage = String::from_utf8_lossy(&usage.stderr);
    assert!(usage.contains("Usage: computwin simulate"), "{usage}");
    assert!(!usage.contains("computwin-core"), "{usage}");
    let version = Command::new(&link).arg("--version").output().unwrap();
    let version = String::from_utf8_lossy(&version.stdout);
    let expected = option_env!("COMPUTWIN_RELEASE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    assert_eq!(version.trim_end(), format!("computwin {expected}"));
}

/// RT-ARCH-771: analyze and simulate with no action do nothing, so they are
/// usage errors naming the action flags instead of a silent exit 0.
#[test]
fn analyze_and_simulate_require_an_action() {
    let graph = graph_fixture();
    let path = graph.path().to_str().unwrap();
    for (command, flags) in [
        (
            "analyze",
            &[
                "--reachability",
                "--articulation-points",
                "--bridges",
                "--edge-connectivity",
            ][..],
        ),
        (
            "simulate",
            &["--fail-cable", "--fail-vertex", "--find-critical"][..],
        ),
    ] {
        let output = cli(&[command, path]);
        assert_eq!(output.status.code(), Some(2), "{command}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        for flag in flags {
            assert!(
                stderr.contains(flag),
                "{command} usage lacks {flag}:\n{stderr}"
            );
        }
        assert!(output.stdout.is_empty(), "{command} printed output");
    }
}

/// XIAO w3 (RT-ARCH-771): a missing design file names the path on the first
/// line of the error, ahead of the bare operating-system reason, in text and
/// in the JSON diagnostic, and so does a missing graph path.
#[test]
fn missing_design_file_error_leads_with_the_path() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.json", "design.v"] {
        let missing = dir.path().join("absent").join(name);
        let path = missing.to_str().unwrap();
        let output = cli(&["validate", path]);
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first = stderr
            .lines()
            .find(|line| line.starts_with("Error: "))
            .unwrap_or_default();
        assert!(
            first.starts_with(&format!("Error: missing project input {path}: "))
                && first.contains("No such file or directory"),
            "{stderr}"
        );
        let output = cli(&["validate", path, "--format", "json"]);
        assert!(!output.status.success());
        let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let message = document["diagnostics"][0]["message"].as_str().unwrap();
        assert!(
            message.starts_with(&format!("missing project input {path}: No such file")),
            "{message}"
        );
    }
    let missing = dir.path().join("absent.graph");
    let path = missing.to_str().unwrap();
    for args in [
        vec!["analyze", path, "--reachability"],
        vec!["trace", path, "--from", "a", "--to", "b"],
    ] {
        let output = cli(&args);
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first = stderr.lines().next().unwrap_or_default();
        assert!(
            first.starts_with(&format!("Error: no graph at {path}. ")),
            "{args:?}: {stderr}"
        );
    }
}

/// XIAO w3 (RT-ARCH-771): a repeated `--fail-cable` name fails that cable
/// once. simulate echoes it once and reports what one `--fail-cable` reports,
/// and both commands say the repeat was ignored.
#[test]
fn repeated_fail_cable_name_is_counted_once() {
    let fixture = two_board_leaf::build(two_board_leaf::Options::default());
    let path = fixture.dir.path().to_str().unwrap();
    let run = |args: &[&str]| {
        let output = cli(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        // Timings differ between runs.
        let stdout = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| !line.trim_start().starts_with("Time:"))
            .collect::<Vec<_>>()
            .join("\n");
        (stdout, String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let (once, _) = run(&["simulate", path, "--fail-cable", "L0.link"]);
    let (twice, stderr) = run(&[
        "simulate",
        path,
        "--fail-cable",
        "L0.link",
        "--fail-cable",
        "L0.link",
    ]);
    assert_eq!(twice, once, "{stderr}");
    assert!(!twice.contains("L0.link, L0.link"), "{twice}");
    assert!(
        stderr.contains("--fail-cable 'L0.link' is repeated; it is failed once"),
        "{stderr}"
    );

    let from = two_board_leaf::node("L0", "h0", 0);
    let to = two_board_leaf::node("L1", "h0", 0);
    let trace = |cables: &[&str]| {
        let mut args = vec!["trace", path, "--from", &from, "--to", &to];
        for cable in cables {
            args.extend(["--fail-cable", cable]);
        }
        run(&args)
    };
    let (once, _) = trace(&["L1.link"]);
    let (twice, stderr) = trace(&["L1.link", "L1.link"]);
    assert_eq!(twice, once, "{stderr}");
    assert!(
        stderr.contains("--fail-cable 'L1.link' is repeated; it is failed once"),
        "{stderr}"
    );
}
