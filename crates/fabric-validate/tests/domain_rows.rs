//! RT-ARCH-808 findings 3, 8 and 15: the rows about reachability domains name their members and
//! conductors by the protocol of the domain's terminals, say whether a domain was declared or
//! inferred, never count a member with no peer as reachable, and never count a terminal's own
//! attachment as a bridge. Expected words and counts follow from the fixtures' parameters.

use std::collections::BTreeSet;

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract, TopologyMetadata,
    VertexAttrs, VertexId,
};
use fabric_validate::domains::{DomainDescriptors, MemberKind, Vocabulary};
use fabric_validate::graph::production_graph_checks_for;
use fabric_validate::{CheckResult, CheckSeverity, GraphContext};
use tempfile::TempDir;

fn id(name: &str) -> HierarchyNodeId {
    HierarchyNodeId::from_stable_name(name)
}

fn protocols(names: &[&str]) -> BTreeSet<MemberKind> {
    names
        .iter()
        .map(|name| MemberKind::Protocol((*name).to_string()))
        .collect()
}

/// Hosts `h0..` each with one NIC, switches `s0..` each with the ports named for it, cables
/// `(a, b, name)` between ports or NICs, and the reachability domains as lists of host numbers.
struct Fixture {
    hosts: usize,
    switches: Vec<(&'static str, Vec<&'static str>)>,
    cables: Vec<(&'static str, &'static str, &'static str)>,
    domains: Vec<Vec<usize>>,
}

fn build(fixture: &Fixture) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let vertices = fixture.hosts
        + fixture
            .switches
            .iter()
            .map(|(_, p)| p.len() + 1)
            .sum::<usize>();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "domain-rows".into(),
            num_vertices: vertices as u64,
            estimated_edges: 16,
        },
    )
    .unwrap();
    let mut hierarchy = Vec::new();
    for host in 0..fixture.hosts {
        let name = format!("h{host}");
        hierarchy.push(HierarchyNodeSpec::new(
            id(&name),
            None,
            HierarchyKind::Compute,
            host as u32,
            host as u32,
            name,
        ));
    }
    for (index, (name, _)) in fixture.switches.iter().enumerate() {
        hierarchy.push(HierarchyNodeSpec::new(
            id(name),
            None,
            HierarchyKind::Switch,
            (fixture.hosts + index) as u32,
            (fixture.hosts + index) as u32,
            *name,
        ));
    }
    let nic = |host: usize| format!("h{host}.nic0");
    let domains = fixture
        .domains
        .iter()
        .map(|members| {
            ReachabilityDomain::new(
                members
                    .iter()
                    .map(|&host| VertexId::from_path(&nic(host)))
                    .collect(),
            )
        })
        .collect();
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Domains(domains))
        .unwrap();
    for host in 0..fixture.hosts {
        let path = nic(host);
        builder
            .add_vertex(
                VertexId::from_path(&path),
                VertexAttrs::new(NodeType::ComputeNic, &path)
                    .with_parent_id(id(&format!("h{host}"))),
            )
            .unwrap();
    }
    for (name, ports) in &fixture.switches {
        for port in ports {
            let path = format!("{name}.{port}");
            builder
                .add_vertex(
                    VertexId::from_path(&path),
                    VertexAttrs::new(NodeType::GenericPort, &path).with_parent_id(id(name)),
                )
                .unwrap();
        }
        let path = format!("{name}#crossbar");
        builder
            .add_vertex(
                VertexId::from_path(&path),
                VertexAttrs::new(NodeType::CrossbarPort, &path).with_parent_id(id(name)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (serial, (a, b, name)) in fixture.cables.iter().enumerate() {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        builder
            .add_edge(
                EdgeId::from_vertices(a, b, serial as u16),
                a,
                b,
                EdgeAttrs::new(*name, 0, 100).with_segment_cable_names(vec![name.to_string()]),
            )
            .unwrap();
    }
    for (name, ports) in &fixture.switches {
        for port in ports {
            let (a, b) = (
                VertexId::from_path(&format!("{name}.{port}")),
                VertexId::from_path(&format!("{name}#crossbar")),
            );
            builder
                .add_forwarding_edge(EdgeId::from_vertices(a, b, 0), a, b, id(name))
                .unwrap();
        }
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

/// `h0 - c0 - s0 - mid - s1 - c2 - h1`: `mid` is the only path between two switching parts and
/// `c0`, `c2` are the hosts' own attachments. One domain holds both hosts.
fn two_switch_chain() -> Fixture {
    Fixture {
        hosts: 2,
        switches: vec![("s0", vec!["p0", "p1"]), ("s1", vec!["q0", "q1"])],
        cables: vec![
            ("h0.nic0", "s0.p0", "c0"),
            ("s0.p1", "s1.q0", "mid"),
            ("s1.q1", "h1.nic0", "c2"),
        ],
        domains: vec![vec![0, 1]],
    }
}

/// Hosts `h0` and `h1` on one leaf; `h2` has no cable. Domains as the engine infers them when
/// the design authors none: the cabled NICs together, the uncabled NIC alone.
fn one_host_uncabled() -> Fixture {
    Fixture {
        hosts: 3,
        switches: vec![("leaf", vec!["p0", "p1"])],
        cables: vec![("h0.nic0", "leaf.p0", "c0"), ("h1.nic0", "leaf.p1", "c1")],
        domains: vec![vec![0, 1], vec![2]],
    }
}

fn run_all(graph: &FabricGraph, descriptors: DomainDescriptors) -> Vec<CheckResult> {
    let ctx = GraphContext { graph };
    production_graph_checks_for(descriptors)
        .iter()
        .map(|check| check.check(&ctx))
        .collect()
}

fn row<'a>(rows: &'a [CheckResult], name: &str) -> &'a CheckResult {
    rows.iter()
        .find(|row| row.check_name() == name)
        .unwrap_or_else(|| panic!("no row {name}"))
}

fn declared(name: &str, kinds: BTreeSet<MemberKind>, members: &[&str]) -> DomainDescriptors {
    DomainDescriptors::declared([(
        name.to_string(),
        kinds,
        members.iter().map(|path| path.to_string()).collect(),
    )])
}

/// Finding 8: one rule, keyed on the protocol of the terminals a domain's members are.
#[test]
fn the_vocabulary_is_keyed_on_the_protocol_of_the_members() {
    let power = Vocabulary::of(&protocols(&["power"]));
    assert_eq!(power.members, "power terminals");
    assert_eq!(power.conductor, "power cord");
    let recovery = Vocabulary::of(&protocols(&["usb", "jtag"]));
    assert_eq!(recovery.members, "JTAG/USB endpoints");
    assert_eq!(recovery.conductor, "JTAG/USB cable");
    let nics = Vocabulary::of(&std::iter::once(MemberKind::Nic).collect());
    assert_eq!(nics.members, "NICs");
    assert_eq!(nics.conductor, "fabric cable");
    let unknown = Vocabulary::of(&BTreeSet::new());
    assert_eq!(unknown.members, "terminals");
    assert_eq!(unknown.conductor, "cable or internal link");
}

/// Finding 8 and 15: the same single point of failure reads as what the domain's members are,
/// for a power domain and for a recovery domain, and the hosts' own attachments are not counted
/// in the row (they stay in the details).
#[test]
fn a_single_conductor_is_named_for_the_domain_it_cuts() {
    let (_dir, graph) = build(&two_switch_chain());
    // The one pair h0-h1 is lost by each of the three cables.
    for (kinds, domain, cut) in [
        (
            protocols(&["power"]),
            "power",
            "power cord mid cuts 1 pair(s) of power terminals",
        ),
        (
            protocols(&["usb", "jtag"]),
            "recovery",
            "JTAG/USB cable mid cuts 1 pair(s) of JTAG/USB endpoints",
        ),
        (
            std::iter::once(MemberKind::Nic).collect(),
            "data",
            "fabric cable mid cuts 1 pair(s) of NICs",
        ),
    ] {
        let rows = run_all(&graph, declared(domain, kinds, &["h0.nic0", "h1.nic0"]));
        let bridges = row(&rows, "graph.no_bridges");
        assert_eq!(
            bridges.severity,
            CheckSeverity::Warning,
            "{}",
            bridges.message
        );
        assert_eq!(
            bridges.message,
            format!("1 single point(s) of failure cut required pairs: {cut}"),
        );
        for retired in [
            "splits the switch fabric",
            "fabric cable bridge",
            "endpoint attachment",
        ] {
            assert!(!bridges.message.contains(retired), "{}", bridges.message);
        }
        let details = bridges.details.as_ref().unwrap();
        assert_eq!(details["endpoint_attachment_cable_bridges"], 2, "{details}");
        assert_eq!(details["fabric_cable_bridges"], 1, "{details}");
        assert_eq!(
            details["sample_attachment_bridges"],
            serde_json::json!(["c0", "c2"])
        );
    }
}

/// Finding 15 without a fabric bridge: only the attachments exist, and the row neither counts
/// them nor changes its severity.
#[test]
fn attachments_alone_are_not_counted_in_the_row() {
    let (_dir, graph) = build(&one_host_uncabled());
    let rows = run_all(&graph, DomainDescriptors::inferred());
    let bridges = row(&rows, "graph.no_bridges");
    assert_eq!(bridges.severity, CheckSeverity::Info, "{}", bridges.message);
    assert!(
        !bridges.message.contains("endpoint attachment cable bridge"),
        "{}",
        bridges.message
    );
    assert!(
        !bridges.message.chars().any(|c| c.is_ascii_digit()),
        "{}",
        bridges.message
    );
    // Two cabled hosts, two attachments, kept in the details.
    assert_eq!(
        bridges.details.as_ref().unwrap()["endpoint_attachment_cable_bridges"],
        2
    );
}

/// Finding 3: an inferred domain is not "declared", and a NIC with no cable is not counted as
/// reachable. The pass or fail of each row is what it was.
#[test]
fn inferred_domains_are_not_declared_and_an_uncabled_nic_is_not_reachable() {
    let (_dir, graph) = build(&one_host_uncabled());
    let rows = run_all(&graph, DomainDescriptors::inferred());

    let mesh = row(&rows, "graph.full_mesh_reachability");
    assert!(mesh.passed, "{}", mesh.message);
    assert_eq!(
        mesh.message,
        "all members reach each other within 1 inferred domain(s): 2 NICs; \
         1 NIC not cabled, not assessed (h2.nic0)"
    );
    let fabric_only = row(&rows, "graph.fabric_only_reachability");
    assert!(fabric_only.passed, "{}", fabric_only.message);
    assert_eq!(
        fabric_only.message,
        "all NIC pairs are reachable through usable fabric paths within 1 inferred domain(s): \
         2 NICs; 1 NIC not cabled, not assessed (h2.nic0)"
    );
    let partitions = row(&rows, "graph.no_partitions");
    assert!(partitions.passed, "{}", partitions.message);
    assert_eq!(
        partitions.message,
        "2 connected components align with 2 inferred reachability domains; \
         1 domain(s) hold one member with no peer to reach"
    );
    for row in [mesh, fabric_only, partitions] {
        for word in ["declared", "explicit", "3 compute"] {
            assert!(!row.message.contains(word), "{}", row.message);
        }
    }

    // The same graph with its domains declared says "declared", and a lone member is "alone in
    // its domain", not "not cabled".
    let rows = run_all(&graph, DomainDescriptors::default());
    let mesh = row(&rows, "graph.full_mesh_reachability");
    assert_eq!(
        mesh.message,
        "all members reach each other within 1 declared domain(s): 2 NICs; \
         1 NIC alone in its domain, not assessed (h2.nic0)"
    );
}

/// A failure names what could not reach what, in the domain's words, and keeps its counts.
#[test]
fn a_failing_row_names_the_members_and_keeps_its_counts() {
    // h0 and h1 are in one declared domain, and h1 has no cable: one pair is unreachable.
    let mut fixture = one_host_uncabled();
    fixture.domains = vec![vec![0, 1, 2]];
    let (_dir, graph) = build(&fixture);
    let rows = run_all(
        &graph,
        declared(
            "power",
            protocols(&["power"]),
            &["h0.nic0", "h1.nic0", "h2.nic0"],
        ),
    );
    let mesh = row(&rows, "graph.full_mesh_reachability");
    assert!(!mesh.passed);
    assert_eq!(mesh.severity, CheckSeverity::Error);
    // The row names where the cut lies: the switches and members on each side (RT-ARCH-808).
    assert_eq!(
        mesh.message,
        "2 required pair(s) of power terminals are unreachable across 1 declared domain(s); \
         no path between 2 components. component 1: PDUs/UPSes leaf; 2 power terminals: \
         h0.nic0, h1.nic0. component 2: 1 power terminal: h2.nic0"
    );
    // The JSON keys are general: members and devices, worded by the domain's vocabulary.
    let cut = &mesh.details.as_ref().unwrap()["cut"]["listed"];
    assert_eq!(cut[0]["devices"], serde_json::json!(["leaf"]));
    assert_eq!(cut[0]["member_count"], 2);
    assert_eq!(cut[0]["members"], serde_json::json!(["h0.nic0", "h1.nic0"]));
    assert!(cut[0].get("nics").is_none() && cut[0].get("switch_devices").is_none());
    let details = mesh.details.as_ref().unwrap();
    assert_eq!(details["unreachable_count"], 2);
    assert_eq!(details["affected_compute_vertices"], 3);
    assert_eq!(details["total_compute"], 3);
}

/// Finding 37: a compute cut names NICs and switches, in the same keys as a power cut.
#[test]
fn a_compute_cut_names_nics_and_switches_in_the_same_keys() {
    let mut fixture = one_host_uncabled();
    fixture.domains = vec![vec![0, 1, 2]];
    let (_dir, graph) = build(&fixture);
    let rows = run_all(&graph, DomainDescriptors::default());
    let mesh = row(&rows, "graph.full_mesh_reachability");
    assert!(!mesh.passed);
    assert!(
        mesh.message.contains(
            "no path between 2 components. component 1: switches leaf; 2 NICs: h0.nic0, h1.nic0. \
             component 2: 1 NIC: h2.nic0"
        ),
        "{}",
        mesh.message
    );
    let cut = &mesh.details.as_ref().unwrap()["cut"]["listed"];
    assert_eq!(cut[0]["devices"], serde_json::json!(["leaf"]));
    assert_eq!(cut[0]["member_count"], 2);
    assert_eq!(cut[0]["members"], serde_json::json!(["h0.nic0", "h1.nic0"]));
}
