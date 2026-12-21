//! The ordinary `racktwin build` artifact must retain the 768 OCP backend
//! compute-to-leaf and leaf-to-spine endpoint pairs. This is a logical cable-end comparison;
//! the source does not establish CompuTwin's generated placement or optics.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use fabric_graph::{FabricGraph, NodeType};
use sha2::{Digest, Sha256};

const DESIGN: &str = "examples/designs/opg256-backend/design.v";
const CSV: &str = "examples/reference/ocp/connectivity-map.csv";
const CSV_SHA256: &str = "00217166a05ea1ce3ff9de4a7ecab7cf0e8c6724bfdfe40f274bc1540ea30b87";
// Translation into the source's GPU-position labels, not a board-assembly fact.
const NIC_TO_GPU: [u8; 8] = [0, 2, 4, 6, 1, 3, 5, 7];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Link {
    server: u8,
    gpu: u8,
    face: u8,
    plane: u8,
    leaf: u8,
    leaf_port: u8,
}

type UplinkLink = (u8, u8, u8, u8, u8); // plane, leaf, leaf cage, spine, spine cage

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn source_links() -> BTreeSet<Link> {
    let bytes = std::fs::read(root().join(CSV)).expect("read pinned OCP connectivity CSV");
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), CSV_SHA256);
    let csv = std::str::from_utf8(&bytes).unwrap();
    let mut lines = csv.lines();
    assert_eq!(
        lines.next().unwrap().trim_end_matches('\r'),
        "plan_id,cable_id,status,type,zone,a_device,a_interface,a_role,b_device,b_interface,b_role"
    );
    let mut all_pairs = BTreeSet::new();
    let mut backend = BTreeSet::new();
    for (line_number, line) in lines.enumerate() {
        assert!(
            !line.contains('"'),
            "CSV line {} uses quoting",
            line_number + 2
        );
        let fields = line.trim_end_matches('\r').split(',').collect::<Vec<_>>();
        assert_eq!(fields.len(), 11, "CSV line {}", line_number + 2);
        assert_eq!(fields[2], "connected");
        assert!(all_pairs.insert((fields[5], fields[6], fields[8], fields[9])));
        if fields[7] != "server" || !fields[6].starts_with("be-gpu") {
            continue;
        }
        assert_eq!(fields[10], "leaf");
        let server = fields[5]
            .strip_prefix("compute-")
            .unwrap()
            .parse::<u8>()
            .unwrap();
        let (gpu, face) = fields[6]
            .strip_prefix("be-gpu")
            .unwrap()
            .split_once("-port")
            .unwrap();
        let gpu = gpu.parse::<u8>().unwrap();
        let face = face.parse::<u8>().unwrap();
        let (plane, leaf) = fields[8]
            .strip_prefix("be-plane-")
            .unwrap()
            .split_once("-leaf-")
            .unwrap();
        let plane = match plane {
            "a" => 0,
            "b" => 1,
            other => panic!("unexpected backend plane {other}"),
        };
        let leaf = leaf.parse::<u8>().unwrap();
        let port = fields[9].split('/').collect::<Vec<_>>();
        assert_eq!(port.len(), 3);
        assert_eq!(port[0], "E1");
        let cage = port[1].parse::<u8>().unwrap();
        let breakout_face = port[2].parse::<u8>().unwrap();
        assert!((1..=32).contains(&server) && gpu < 8 && face < 2);
        assert!((1..=4).contains(&leaf) && (1..=32).contains(&cage));
        assert!((1..=2).contains(&breakout_face));
        assert_eq!(face, plane);
        assert!(backend.insert(Link {
            server,
            gpu,
            face,
            plane,
            leaf,
            leaf_port: (cage - 1) * 2 + breakout_face - 1,
        }));
    }
    assert_eq!(all_pairs.len(), 896);
    assert_eq!(backend.len(), 512);
    backend
}

fn source_uplink_links() -> BTreeSet<UplinkLink> {
    let bytes = std::fs::read(root().join(CSV)).expect("read pinned OCP connectivity CSV");
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), CSV_SHA256);
    let mut links = BTreeSet::new();
    for row in std::str::from_utf8(&bytes).unwrap().lines().skip(1) {
        let fields = row.trim_end_matches('\r').split(',').collect::<Vec<_>>();
        assert_eq!(fields.len(), 11);
        if fields[7] != "leaf" || fields[10] != "spine" || !fields[5].starts_with("be-") {
            continue;
        }
        let (plane, leaf) = fields[5]
            .strip_prefix("be-plane-")
            .unwrap()
            .split_once("-leaf-")
            .unwrap();
        let (spine_plane, spine) = fields[8]
            .strip_prefix("be-plane-")
            .unwrap()
            .split_once("-spine-")
            .unwrap();
        assert_eq!(plane, spine_plane);
        let plane = match plane {
            "a" => 0,
            "b" => 1,
            other => panic!("unexpected plane {other}"),
        };
        assert!(links.insert((
            plane,
            leaf.parse().unwrap(),
            fields[6].strip_prefix("E1/").unwrap().parse().unwrap(),
            spine.parse().unwrap(),
            fields[9].strip_prefix("E1/").unwrap().parse().unwrap()
        )));
    }
    assert_eq!(links.len(), 256);
    links
}

fn compute_owner(path: &str) -> (u8, u8, u8) {
    let suffix = path
        .strip_prefix("DC/HALL/ROW_0/RACK_")
        .unwrap_or_else(|| panic!("unexpected compute path {path}"));
    let (rack, suffix) = suffix.split_once("/node").unwrap();
    let (node, port) = suffix.split_once("/nic").unwrap();
    let rack = rack.parse::<u8>().unwrap();
    let node = node.parse::<u8>().unwrap();
    let port = port.parse::<u8>().unwrap();
    assert!(
        rack < 8 && node < 4 && port < 16,
        "unexpected compute path {path}"
    );
    (
        rack * 4 + node + 1,
        NIC_TO_GPU[(port / 2) as usize],
        port % 2,
    )
}

fn leaf_owner(path: &str) -> (u8, u8, u8) {
    let suffix = path
        .strip_prefix("DC/HALL/ROW_0/LEAF_RACK_")
        .unwrap_or_else(|| panic!("unexpected leaf path {path}"));
    let (rack, port) = suffix.split_once("/leaf/p").unwrap();
    let rack = rack.parse::<u8>().unwrap();
    let port = port.parse::<u8>().unwrap();
    assert!(rack < 8 && port < 96, "unexpected leaf path {path}");
    (rack % 2, rack / 2 + 1, port)
}

fn saved_graph_links(graph: &FabricGraph) -> BTreeSet<Link> {
    let mut computes = BTreeMap::new();
    let mut leaves = BTreeMap::new();
    for vertex in graph.vertices() {
        match vertex.node_type() {
            NodeType::ComputeNic => {
                assert!(computes
                    .insert(vertex.path().to_owned(), compute_owner(vertex.path()))
                    .is_none());
            }
            NodeType::LeafPort => {
                assert!(leaves
                    .insert(vertex.path().to_owned(), leaf_owner(vertex.path()))
                    .is_none());
            }
            _ => {}
        }
    }
    assert_eq!(computes.len(), 512, "32 servers × 16 backend faces");
    assert_eq!(
        leaves.len(),
        768,
        "8 backend leaves × 96 populated logical ports"
    );

    // Every persisted strand must agree on both ends of its cable. Counting
    // raw edges would silently accept one cable as many independent links.
    let mut cables = BTreeMap::new();
    for edge in graph.edges() {
        let (a, b) = edge.endpoints().expect("reopened edge endpoints");
        let ends = match (a.node_type(), b.node_type()) {
            (NodeType::ComputeNic, NodeType::LeafPort) => Some((a.path(), b.path())),
            (NodeType::LeafPort, NodeType::ComputeNic) => Some((b.path(), a.path())),
            (NodeType::ComputeNic, NodeType::CrossbarPort)
            | (NodeType::CrossbarPort, NodeType::ComputeNic) => None,
            (NodeType::ComputeNic, other) | (other, NodeType::ComputeNic) => {
                panic!("unexpected persisted compute cable endpoint type {other:?}")
            }
            _ => None,
        };
        let Some((compute, leaf)) = ends else {
            continue;
        };
        let &(server, gpu, face) = computes.get(compute).unwrap();
        let &(plane, leaf, leaf_port) = leaves.get(leaf).unwrap();
        assert!(
            leaf_port < 64,
            "backend server cable uses a modeled uplink port"
        );
        let link = Link {
            server,
            gpu,
            face,
            plane,
            leaf,
            leaf_port,
        };
        match cables.insert(edge.cable_id().expect("physical cable relation"), link) {
            Some(previous) => assert_eq!(previous, link, "one cable has mixed endpoint pairs"),
            None => {}
        }
    }
    assert_eq!(cables.len(), 512, "512 distinct backend cable identities");
    let links = cables.into_values().collect::<BTreeSet<_>>();
    assert_eq!(
        links.len(),
        512,
        "each backend cable occupies a unique pair"
    );
    links
}

fn spine_owner(path: &str) -> (u8, u8, u8) {
    let suffix = path
        .strip_prefix("DC/HALL/PLANE_")
        .unwrap_or_else(|| panic!("unexpected spine path {path}"));
    let (plane, suffix) = suffix.split_once("/SPINE_ROW/SPINE_RACK_").unwrap();
    let (spine, port) = suffix.split_once("/spine/p").unwrap();
    let (plane, spine, port) = (
        plane.parse::<u8>().unwrap(),
        spine.parse::<u8>().unwrap(),
        port.parse::<u8>().unwrap(),
    );
    assert!(plane < 2 && spine < 2 && port < 64);
    (plane, spine + 1, port + 1)
}

fn saved_graph_uplinks(graph: &FabricGraph) -> BTreeSet<UplinkLink> {
    let mut cables = BTreeMap::new();
    for edge in graph.edges() {
        let (a, b) = edge.endpoints().expect("reopened edge endpoints");
        let (leaf, spine) = match (a.node_type(), b.node_type()) {
            (NodeType::LeafPort, NodeType::SpinePort) => (a.path(), b.path()),
            (NodeType::SpinePort, NodeType::LeafPort) => (b.path(), a.path()),
            _ => continue,
        };
        let (plane, leaf, port) = leaf_owner(leaf);
        assert!((64..96).contains(&port));
        let (spine_plane, spine, spine_cage) = spine_owner(spine);
        assert_eq!(plane, spine_plane);
        let link = (plane, leaf, port - 64 + 33, spine, spine_cage);
        match cables.insert(edge.cable_id().expect("physical cable relation"), link) {
            Some(previous) => {
                assert_eq!(previous, link, "one uplink cable has mixed endpoint pairs")
            }
            None => {}
        }
    }
    assert_eq!(cables.len(), 256, "256 distinct uplink cable identities");
    let links = cables.into_values().collect::<BTreeSet<_>>();
    assert_eq!(links.len(), 256);
    links
}

fn compare(actual: &BTreeSet<Link>, expected: &BTreeSet<Link>) -> Result<(), String> {
    if actual == expected {
        return Ok(());
    }
    let missing = expected.difference(actual).take(2).collect::<Vec<_>>();
    let unexpected = actual.difference(expected).take(2).collect::<Vec<_>>();
    Err(format!(
        "saved GraphIR backend endpoint mismatch: missing {missing:?}; unexpected {unexpected:?}"
    ))
}

fn build_saved_graph() -> (tempfile::TempDir, FabricGraph) {
    let temp = tempfile::tempdir().unwrap();
    let graph_path = temp.path().join("ocp.graph");
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("build")
        .arg(root().join(DESIGN))
        .arg("-o")
        .arg(&graph_path)
        .output()
        .expect("run native computwin build");
    assert!(
        output.status.success(),
        "native computwin build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let (graph, index) = crate::common::graph_of_saved_model(&graph_path);
    let reopened = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(&graph_path)
        .args(["--format", "json"])
        .output()
        .expect("run native computwin validate on saved GraphIR");
    assert!(
        reopened.status.success(),
        "native saved-graph validation failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&reopened.stdout),
        String::from_utf8_lossy(&reopened.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&reopened.stdout).expect("saved-graph validation JSON");
    assert_eq!(report["passed"], true);
    assert_eq!(report["authority"]["policy"], "diagnostic_review");
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");

    let strict = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .arg("validate")
        .arg(&graph_path)
        .args(["--require-checked", "--format", "json"])
        .output()
        .expect("run strict native validation on saved GraphIR");
    assert!(
        !strict.status.success(),
        "unproved OCP graph must fail strict authority policy:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&strict.stdout),
        String::from_utf8_lossy(&strict.stderr)
    );
    let strict_error = String::from_utf8_lossy(&strict.stderr);
    assert!(
        strict_error.contains("requires checked authority")
            && strict_error.contains("diagnostic_only"),
        "strict validation must identify the missing checked chain: {strict_error}"
    );
    (index, graph)
}

#[test]
fn cli_saved_graph_matches_all_768_published_backend_pairs() {
    let (_temp, graph) = build_saved_graph();
    let actual = saved_graph_links(&graph);
    let expected = source_links();
    compare(&actual, &expected).unwrap();
    assert_eq!(saved_graph_uplinks(&graph), source_uplink_links());
}

#[test]
fn count_preserving_saved_graph_uplink_rewire_is_rejected() {
    let (_temp, graph) = build_saved_graph();
    let mut actual = saved_graph_uplinks(&graph);
    let expected = source_uplink_links();
    let mut first = (0, 1, 33, 1, 1);
    let mut second = (0, 1, 34, 1, 2);
    assert!(actual.remove(&first));
    assert!(actual.remove(&second));
    std::mem::swap(&mut first.4, &mut second.4);
    assert!(actual.insert(first));
    assert!(actual.insert(second));
    assert_eq!(actual.len(), expected.len());
    assert_eq!(actual.symmetric_difference(&expected).count(), 4);
}

#[test]
fn count_preserving_saved_graph_pair_rewire_is_rejected() {
    let (_temp, graph) = build_saved_graph();
    let mut actual = saved_graph_links(&graph);
    let expected = source_links();
    let mut first = *actual
        .iter()
        .find(|link| link.server == 1 && link.gpu == 0 && link.face == 0)
        .unwrap();
    let mut second = *actual
        .iter()
        .find(|link| link.server == 1 && link.gpu == 1 && link.face == 0)
        .unwrap();
    assert_eq!((first.plane, first.leaf), (second.plane, second.leaf));
    assert!(actual.remove(&first));
    assert!(actual.remove(&second));
    std::mem::swap(&mut first.leaf, &mut second.leaf);
    std::mem::swap(&mut first.leaf_port, &mut second.leaf_port);
    assert!(actual.insert(first));
    assert!(actual.insert(second));
    assert_eq!(actual.len(), 512);
    let error = compare(&actual, &expected).expect_err("same-count rewire must fail");
    assert!(error.contains("saved GraphIR backend endpoint mismatch"));
}
