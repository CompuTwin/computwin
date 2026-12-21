//! RT-ARCH-089: connector active-pair profile evidence.
//!
//! The rows here are hand-built. The checked lowering that derives them from a
//! validated resolved expansion is covered in `fabric-trust` and
//! `fabric-verify`; these tests pin the persisted contract itself: exact
//! round trip, versioning, absence and fail-closed mutation.

use fabric_graph::{
    write_connector_profile_evidence, ConnectorProfileEvidenceRows, EdgeAttrs, EdgeId, EdgeSink,
    ExactLaneRate, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec,
    NodeType, PackedConnectorFaceProfile, ReachabilityScopeContract, SwitchTierAssignment,
    SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId, CONNECTOR_PROFILE_EVIDENCE_FILES,
    CURRENT_GRAPH_FORMAT_VERSION,
};

/// Test-local profile catalog: MPO8 has eight positions and four pairs;
/// MPO12 has twelve positions, four pairs and four unused positions.
const CATALOG: &str = concat!(
    r#"{"Mpo12":{"active_pairs":[{"rx_position":11,"tx_position":0},"#,
    r#"{"rx_position":10,"tx_position":1},{"rx_position":9,"tx_position":2},"#,
    r#"{"rx_position":8,"tx_position":3}],"position_count":12,"#,
    r#""unused_positions":[4,5,6,7]},"#,
    r#""Mpo8":{"active_pairs":[{"rx_position":7,"tx_position":0},"#,
    r#"{"rx_position":6,"tx_position":1},{"rx_position":5,"tx_position":2},"#,
    r#"{"rx_position":4,"tx_position":3}],"position_count":8,"unused_positions":[]}}"#,
);

const CABLES: [(&str, &str, &str, u16); 2] = [
    ("mpo8-cable", "node0.nic0", "leaf.p0", 8),
    ("mpo12-cable", "node0.nic1", "leaf.p1", 12),
];

fn digest(bytes: &[u8]) -> String {
    fabric_graph::connector_profiles::connector_catalog_bytes_digest(bytes)
}

/// A graph with one 8-strand MPO8 cable and one 12-strand MPO12
/// cable between a compute node and a leaf switch.
fn base_graph() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let leaf = HierarchyNodeId::from_stable_name("leaf");
    let node = HierarchyNodeId::from_stable_name("node0");
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "connector-profiles".into(),
            num_vertices: 4,
            estimated_edges: 20,
        },
        CABLES.len() as u64,
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(leaf, None, HierarchyKind::Switch, 0, 0, "leaf")
                    .with_switch_tier(Some(SwitchTierAssignment {
                        ordinal: 0,
                        role: SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    })),
                HierarchyNodeSpec::new(node, None, HierarchyKind::Compute, 1, 1, "node0"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, kind, parent) in [
        ("node0.nic0", NodeType::ComputeNic, node),
        ("node0.nic1", NodeType::ComputeNic, node),
        ("leaf.p0", NodeType::LeafPort, leaf),
        ("leaf.p1", NodeType::LeafPort, leaf),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(kind, path).with_parent_id(parent),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (cable, a, b, strands) in CABLES {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        for strand in 0..strands {
            builder
                .add_edge(
                    EdgeId::from_vertices(a, b, strand),
                    a,
                    b,
                    EdgeAttrs::new(cable, strand, 100),
                )
                .unwrap();
        }
    }
    builder.finish().unwrap();
    dir
}

fn face(cage: u32, profile: u32, port_start: u32) -> PackedConnectorFaceProfile {
    PackedConnectorFaceProfile {
        cage,
        face_ordinal: 0,
        profile,
        active_pairs: 4,
        cage_capacity_gbps: 400,
        port_start,
        port_count: 1,
        reserved: 0,
    }
}

/// Two 400 Gbps cages per side: node and leaf ends of each cable.
fn rows() -> ConnectorProfileEvidenceRows {
    ConnectorProfileEvidenceRows {
        connector_catalog_canonical_json: CATALOG.as_bytes().to_vec(),
        connector_catalog_digest: digest(CATALOG.as_bytes()),
        profiles: vec!["Mpo12".into(), "Mpo8".into()],
        cage_count: 4,
        faces: vec![face(0, 1, 0), face(1, 1, 1), face(2, 0, 2), face(3, 0, 3)],
        face_ports: ["node0.nic0", "leaf.p0", "node0.nic1", "leaf.p1"]
            .into_iter()
            .map(VertexId::from_path)
            .collect(),
    }
}

fn evidence_graph() -> tempfile::TempDir {
    let dir = base_graph();
    write_connector_profile_evidence(dir.path(), &rows()).unwrap();
    dir
}

fn rewrite(dir: &std::path::Path, relative: &str, mutate: impl FnOnce(&mut Vec<u8>)) {
    let path = dir.join(relative);
    let mut bytes = std::fs::read(&path).unwrap();
    mutate(&mut bytes);
    std::fs::write(path, bytes).unwrap();
}

fn set_version(dir: &std::path::Path, version: u32) {
    rewrite(dir, "meta.json", |bytes| {
        let mut meta: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        meta["version"] = version.into();
        *bytes = serde_json::to_vec(&meta).unwrap();
    });
}

#[test]
fn graphir_persists_versioned_active_pair_profile_evidence_and_rejects_mutation() {
    assert_eq!(CURRENT_GRAPH_FORMAT_VERSION, 1);

    // A graph lowered without the checked table carries no lane evidence.
    let plain = base_graph();
    let opened = FabricGraph::open(plain.path()).unwrap();
    assert_eq!(opened.metadata().version, CURRENT_GRAPH_FORMAT_VERSION);
    assert!(opened.connector_profile_evidence().is_none());
    // Another graph format is rejected with the common message.
    set_version(plain.path(), 2);
    let error = FabricGraph::open(plain.path())
        .err()
        .expect("another graph format must be rejected");
    assert!(
        error
            .to_string()
            .contains("unsupported graph format: found 2, accepted 1"),
        "{error}"
    );

    // Exact write/mmap round trip.
    let dir = evidence_graph();
    let graph = FabricGraph::open(dir.path()).unwrap();
    let evidence = graph
        .connector_profile_evidence()
        .expect("profile evidence");
    assert_eq!(
        evidence.connector_catalog_digest(),
        digest(CATALOG.as_bytes())
    );
    assert_eq!(evidence.cage_count(), 4);
    let faces = evidence
        .faces()
        .map(|face| {
            (
                face.cage,
                face.face_ordinal,
                face.profile.to_string(),
                face.active_pairs,
                face.cage_capacity_gbps,
                face.ports().collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    let expected_rows = rows();
    assert_eq!(faces.len(), expected_rows.faces.len());
    for (index, (actual, expected)) in faces.iter().zip(&expected_rows.faces).enumerate() {
        assert_eq!(actual.0, expected.cage);
        assert_eq!(actual.1, expected.face_ordinal);
        assert_eq!(actual.2, expected_rows.profiles[expected.profile as usize]);
        assert_eq!(actual.3, expected.active_pairs);
        assert_eq!(actual.4, expected.cage_capacity_gbps);
        assert_eq!(actual.5, vec![expected_rows.face_ports[index]]);
    }
    assert_eq!(
        std::fs::read(dir.path().join("identity/connector_catalog.json")).unwrap(),
        CATALOG.as_bytes(),
        "the committed catalog bytes are retained exactly"
    );
    drop(graph);

    // Writing twice, or beside a graph of another format, is refused.
    assert!(write_connector_profile_evidence(dir.path(), &rows()).is_err());
    let other = base_graph();
    set_version(other.path(), 2);
    assert!(write_connector_profile_evidence(other.path(), &rows()).is_err());

    // Every persisted field, the table version and the graph version are
    // load-bearing: one mutation each must fail open.
    type Mutation = (&'static str, Box<dyn Fn(&std::path::Path)>);
    let header = "identity/connector_profiles.json";
    let row_file = "identity/connector_face_profiles.bin";
    let mut mutations: Vec<Mutation> = vec![
        (
            "table schema version",
            Box::new(move |dir| {
                rewrite(dir, header, |bytes| {
                    let text = String::from_utf8(bytes.clone()).unwrap();
                    *bytes = text
                        .replace(
                            fabric_graph::connector_profiles::CONNECTOR_PROFILE_EVIDENCE_SCHEMA,
                            "computwin.graphir.connector-profile-evidence/v2",
                        )
                        .into_bytes();
                })
            }),
        ),
        (
            "catalog digest",
            Box::new(move |dir| {
                rewrite(dir, header, |bytes| {
                    let text = String::from_utf8(bytes.clone()).unwrap();
                    *bytes = text.replace("sha256:", "sha256:0").into_bytes();
                })
            }),
        ),
        (
            "catalog bytes",
            Box::new(|dir| {
                rewrite(dir, "identity/connector_catalog.json", |bytes| {
                    bytes.push(b' ');
                })
            }),
        ),
        (
            "profile order",
            Box::new(move |dir| {
                rewrite(dir, header, |bytes| {
                    let text = String::from_utf8(bytes.clone()).unwrap();
                    *bytes = text
                        .replace(r#"["Mpo12","Mpo8"]"#, r#"["Mpo8","Mpo12"]"#)
                        .into_bytes();
                })
            }),
        ),
        (
            "graph format version 2",
            Box::new(|dir| set_version(dir, 2)),
        ),
        (
            "missing table file",
            Box::new(|dir| {
                std::fs::remove_file(dir.join("identity/connector_face_ports.bin")).unwrap()
            }),
        ),
        (
            "port vertex",
            Box::new(|dir| {
                rewrite(dir, "identity/connector_face_ports.bin", |bytes| {
                    bytes[0] ^= 0x55;
                })
            }),
        ),
    ];
    // Each u32 field of the first row: cage, face_ordinal, profile,
    // active_pairs, cage_capacity_gbps, port_start, port_count, reserved.
    for field in 0..8usize {
        mutations.push((
            [
                "row cage",
                "row face ordinal",
                "row profile",
                "row active pairs",
                "row capacity",
                "row port start",
                "row port count",
                "row reserved",
            ][field],
            Box::new(move |dir| {
                rewrite(dir, row_file, |bytes| {
                    let offset = field * 4;
                    let value = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
                    let mutated = if field == 4 { 0 } else { value + 1 };
                    bytes[offset..offset + 4].copy_from_slice(&mutated.to_le_bytes());
                })
            }),
        ));
    }
    for (name, mutate) in &mutations {
        let dir = evidence_graph();
        mutate(dir.path());
        assert!(
            FabricGraph::open(dir.path()).is_err(),
            "mutation '{name}' must fail open"
        );
    }

    // Negative control: the strand-halving value 6 for a 12-strand MPO12 face
    // contradicts the committed profile and is rejected.
    let dir = base_graph();
    let mut halved = rows();
    halved.faces[2].active_pairs = 6;
    write_connector_profile_evidence(dir.path(), &halved).unwrap();
    let error = FabricGraph::open(dir.path())
        .err()
        .expect("6-pair MPO12 must fail");
    assert!(
        error.to_string().contains("records 6 active pairs"),
        "{error}"
    );
}

#[test]
fn the_connector_profile_schema_is_v1_and_any_other_is_rejected() {
    use fabric_graph::connector_profiles::CONNECTOR_PROFILE_EVIDENCE_SCHEMA;

    assert_eq!(
        CONNECTOR_PROFILE_EVIDENCE_SCHEMA,
        "computwin.graphir.connector-profile-evidence/v1"
    );
    let dir = evidence_graph();
    FabricGraph::open(dir.path()).expect("v1 connector profile schema");
    let header_path = dir.path().join("identity/connector_profiles.json");
    let mut header: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&header_path).unwrap()).unwrap();
    assert_eq!(header["schema"], CONNECTOR_PROFILE_EVIDENCE_SCHEMA);

    for other in [
        "racktwin.graphir.connector-profile-evidence/v1",
        "computwin.graphir.connector-profile-evidence/v2",
        "computwin.graphir.connector-profile-evidence/v0",
        "",
    ] {
        header["schema"] = other.into();
        let bytes = serde_json::to_vec_pretty(&header).unwrap();
        std::fs::write(&header_path, &bytes).unwrap();
        let error = FabricGraph::open(dir.path())
            .err()
            .unwrap_or_else(|| panic!("{other:?} must be rejected"));
        assert!(
            error.to_string().contains(&format!(
                "unsupported connector profile evidence format: found {other}, accepted \
                 {CONNECTOR_PROFILE_EVIDENCE_SCHEMA}"
            )),
            "{other:?}: {error}"
        );
        assert_eq!(std::fs::read(&header_path).unwrap(), bytes);
    }
}

#[test]
fn canonical_mpo12_keeps_12_positions_4_pairs_4_unused_through_graphir() {
    let dir = evidence_graph();
    let graph = FabricGraph::open(dir.path()).unwrap();
    let evidence = graph.connector_profile_evidence().unwrap();
    let mpo12 = evidence
        .faces()
        .find(|face| face.profile == "Mpo12")
        .expect("MPO12 face");
    assert_eq!(mpo12.geometry.position_count, 12);
    assert_eq!(mpo12.geometry.active_pair_count(), 4);
    assert_eq!(mpo12.active_pairs, 4);
    assert_eq!(mpo12.geometry.unused_positions, vec![4, 5, 6, 7]);
    let mpo8 = evidence.profile("Mpo8").unwrap();
    assert_eq!(
        (
            mpo8.position_count,
            mpo8.active_pair_count(),
            mpo8.unused_positions.len()
        ),
        (8, 4, 0)
    );

    // Physical cable strand counts are preserved and never consulted for pairs.
    for (cable, _, _, strands) in CABLES {
        let cable_id = graph.cable_id_by_name(cable).unwrap();
        let count = graph
            .edges()
            .filter(|edge| edge.cable_id() == Some(cable_id))
            .count();
        assert_eq!(count, usize::from(strands), "{cable}");
    }

    // The persisted 6-pair strand-halving mutation also fails at GraphIR.
    let dir = evidence_graph();
    rewrite(
        dir.path(),
        "identity/connector_face_profiles.bin",
        |bytes| {
            let offset = 2 * 32 + 12; // row 2 (node MPO12 face), active_pairs
            bytes[offset..offset + 4].copy_from_slice(&6u32.to_le_bytes());
        },
    );
    assert!(FabricGraph::open(dir.path()).is_err());
}

#[test]
fn exact_rational_lane_rate_is_reproducible_after_graphir_round_trip() {
    let dir = evidence_graph();
    let graph = FabricGraph::open(dir.path()).unwrap();
    let evidence = graph.connector_profile_evidence().unwrap();
    for cage in 0..evidence.cage_count() {
        assert_eq!(
            evidence.exact_lane_rate(cage),
            Some(ExactLaneRate {
                numerator: 100,
                denominator: 1
            }),
            "cage {cage}: 400 Gbps over four persisted pairs"
        );
    }
    assert_eq!(evidence.exact_lane_rate(evidence.cage_count()), None);

    // Negative control: a forged 6-pair MPO12 (which would yield 200/3) is
    // rejected by the committed catalog rather than reported, whether the
    // row alone or the catalog bytes are rewritten.
    let dir = base_graph();
    let mut forged = rows();
    forged.faces[3].active_pairs = 6;
    write_connector_profile_evidence(dir.path(), &forged).unwrap();
    assert!(FabricGraph::open(dir.path()).is_err());

    let dir = evidence_graph();
    rewrite(dir.path(), "identity/connector_catalog.json", |bytes| {
        let text = String::from_utf8(bytes.clone()).unwrap();
        *bytes = text
            .replace(
                r#""unused_positions":[4,5,6,7]"#,
                r#""unused_positions":[4,5,6]"#,
            )
            .into_bytes();
    });
    let error = FabricGraph::open(dir.path()).err().expect("forged catalog");
    assert!(error.to_string().contains("hash to"), "{error}");
}

#[test]
fn every_profile_table_file_is_required_together() {
    for missing in CONNECTOR_PROFILE_EVIDENCE_FILES {
        let dir = evidence_graph();
        std::fs::remove_file(dir.path().join(missing)).unwrap();
        assert!(
            FabricGraph::open(dir.path()).is_err(),
            "missing '{missing}' must fail open"
        );
    }
}
