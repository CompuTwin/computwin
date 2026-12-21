use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};

use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec,
    NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_model::breakout::default_connector_catalog;
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ConnectionDef, FabricDef, GraphHierarchyNodeDef, PortDef, PortDirection,
    PositionDef, RackDef, RackEnvelopeMm, SwitchDef,
};
use fabric_trust::{connector_catalog_digest, graph_artifact_digest, DigestError};

fn connection(src: &str, dst: &str, strands: u16) -> ConnectionDef {
    ConnectionDef {
        src_path: src.into(),
        dst_path: dst.into(),
        positions: strands,
        length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    }
}

#[test]
fn connector_catalog_digest_binds_active_pairs_and_complete_position_profile() {
    let catalog = default_connector_catalog();
    let expected = connector_catalog_digest(&catalog).expect("connector catalog digest");

    let mut changed_pairs = catalog.clone();
    changed_pairs
        .get_mut("Mpo8")
        .expect("standard MPO8 connector")
        .active_pairs
        .swap(0, 1);
    assert_ne!(
        expected,
        connector_catalog_digest(&changed_pairs).expect("changed active-pair digest")
    );

    let mut changed_positions = catalog;
    let changed_profile = changed_positions
        .get_mut("Mpo8")
        .expect("standard MPO8 connector");
    changed_profile.position_count += 1;
    changed_profile.unused_positions.push(8);
    changed_profile
        .validate()
        .expect("mutated profile remains exhaustive");
    assert_ne!(
        expected,
        connector_catalog_digest(&changed_positions).expect("changed position-profile digest")
    );
}

#[test]
fn fabric_digest_binds_lowering_hierarchy_semantics() {
    let mut fabric = FabricDef {
        internal_topology: None,
        name: "persisted".into(),
        connections: vec![connection("a", "b", 2)],
        ..FabricDef::default()
    };
    let expected = fabric_trust::fabric_def_identity(&fabric).unwrap();

    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        local_id: "runtime".into(),
        path: "runtime".into(),
        parent_path: None,
        kind: NodeKind::Rack,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    });
    assert_ne!(
        expected,
        fabric_trust::fabric_def_identity(&fabric).unwrap()
    );

    fabric.name = "persisted-change".into();
    assert_ne!(
        expected,
        fabric_trust::fabric_def_identity(&fabric).unwrap()
    );
}

#[test]
fn fabric_digest_binds_exact_logical_plane_ordinal() {
    let mut fabric = FabricDef::new("logical-plane-digest");
    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        local_id: "plane".into(),
        path: "opaque-plane".into(),
        parent_path: None,
        kind: NodeKind::Plane,
        logical_plane_ordinal: Some(0),
        sibling_order: 0,
        traversal_order: 0,
    });
    let expected = fabric_trust::fabric_def_identity(&fabric).unwrap();

    fabric.graph_hierarchy[0].logical_plane_ordinal = Some(2);
    assert_ne!(
        expected,
        fabric_trust::fabric_def_identity(&fabric).unwrap()
    );
}

#[test]
fn fabric_digest_binds_persisted_switch_populated_port_prefix() {
    let mut fabric = FabricDef::new("populated-prefix");
    fabric.switches.push(SwitchDef {
        name: "leaf".into(),
        path: "leaf".into(),
        tier: "leaf".into(),
        num_ports: 4,
        ports: (0..4)
            .map(|index| PortDef {
                index,
                path: format!("leaf.p{index}"),
                direction: PortDirection::Down,
            })
            .collect(),
        ..SwitchDef::default()
    });

    let full_capacity = fabric_trust::fabric_def_identity(&fabric).unwrap();
    fabric.switches[0].populated_ports = Some(2);
    let populated_prefix = fabric_trust::fabric_def_identity(&fabric).unwrap();
    assert_ne!(full_capacity, populated_prefix);

    let reloaded: FabricDef =
        serde_json::from_slice(&serde_json::to_vec(&fabric).unwrap()).unwrap();
    assert_eq!(reloaded.switches[0].populated_ports, Some(2));
    assert_eq!(
        populated_prefix,
        fabric_trust::fabric_def_identity(&reloaded).unwrap()
    );
}

#[test]
fn fabric_digest_survives_exact_pathological_float_persistence() {
    const EXACT: f64 = 51.248178375505404;
    const EXACT_BITS: u64 = 0x4049_9fc4_4f1b_2f60;
    assert_eq!(EXACT.to_bits(), EXACT_BITS);

    let mut fabric = FabricDef::new("exact-float-persistence");
    fabric.racks.push(RackDef {
        id: "rack".into(),
        row: None,
        position: None,
        position_3d: Some(PositionDef {
            x: 0.375,
            y: EXACT,
            z: 0.375,
        }),
        rack_type: "test".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    let mut reloaded: FabricDef =
        serde_json::from_slice(&serde_json::to_vec_pretty(&fabric).unwrap()).unwrap();
    reloaded.graph_hierarchy = fabric.graph_hierarchy.clone();
    reloaded.hierarchy_node_kinds = fabric.hierarchy_node_kinds.clone();

    assert_eq!(
        reloaded.racks[0]
            .position_3d
            .expect("rack position")
            .y
            .to_bits(),
        EXACT_BITS
    );
    assert_eq!(
        fabric_trust::fabric_def_identity(&fabric).unwrap(),
        fabric_trust::fabric_def_identity(&reloaded).unwrap()
    );
}

#[test]
fn graph_digest_covers_relative_artifact_bytes_but_excludes_trust_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "digest-graph".into(),
            num_vertices: 0,
            estimated_edges: 0,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("digest-graph-root");
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                root,
                None,
                HierarchyKind::Datacenter,
                0,
                0,
                "digest-graph-root",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    let evidence_path = dir.path().join("exact-evidence.bin");
    fs::write(&evidence_path, b"one").unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();

    assert_eq!(graph.artifact_dir(), dir.path());
    let initial = graph_artifact_digest(&graph).unwrap();

    fs::create_dir(dir.path().join("trust")).unwrap();
    fs::write(dir.path().join("trust/certificate.json"), b"self reference").unwrap();
    fs::write(dir.path().join("lower.receipt.json"), b"root receipt").unwrap();
    assert_eq!(initial, graph_artifact_digest(&graph).unwrap());

    // A graph handle binds the exact regular-file snapshot that it opened.
    // Later path replacement cannot silently change the receipt for the
    // already-open mmap-backed graph.
    fs::write(&evidence_path, b"two").unwrap();
    assert!(graph_artifact_digest(&graph).is_err());
    let reopened = FabricGraph::open(dir.path()).unwrap();
    let with_changed_evidence = graph_artifact_digest(&reopened).unwrap();
    assert_ne!(initial, with_changed_evidence);

    let large_path = dir.path().join("large-evidence.bin");
    fs::write(&large_path, vec![0x5a; 200_000]).unwrap();
    let large_graph = FabricGraph::open(dir.path()).unwrap();
    let large_digest = graph_artifact_digest(&large_graph).unwrap();
    // The write lands right after the open, inside the same clock tick on a coarse-stamp
    // kernel; the open graph refuses it anyway (RT-ARCH-971, which retires the retry loop that
    // RT-ARCH-481 needed here).
    let mut large_file = OpenOptions::new().write(true).open(&large_path).unwrap();
    large_file.seek(SeekFrom::Start(100_000)).unwrap();
    large_file.write_all(&[0xa5]).unwrap();
    large_file.flush().unwrap();
    assert!(graph_artifact_digest(&large_graph).is_err());
    let reopened = FabricGraph::open(dir.path()).unwrap();
    assert_ne!(large_digest, graph_artifact_digest(&reopened).unwrap());
}

/// RT-ARCH-971, counted: open, rewrite with the same length at once, digest. On a kernel with
/// coarse file stamps the old reader vouched for the new bytes whenever the rewrite shared the
/// tick of the file's creation; the loop makes the odds of that visible instead of leaving it to
/// luck. The count is the number of rounds in which the digest still succeeded.
#[test]
fn a_same_length_rewrite_right_after_open_is_never_vouched_for() {
    const ROUNDS: usize = 300;
    let dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "digest-rewrite-loop".into(),
            num_vertices: 0,
            estimated_edges: 0,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("digest-rewrite-loop-root");
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                root,
                None,
                HierarchyKind::Datacenter,
                0,
                0,
                "digest-rewrite-loop-root",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    let evidence_path = dir.path().join("exact-evidence.bin");
    let mut vouched_for_new_bytes = 0usize;
    for round in 0..ROUNDS {
        let (old, new): (&[u8], &[u8]) = if round % 2 == 0 {
            (b"one", b"two")
        } else {
            (b"two", b"one")
        };
        fs::write(&evidence_path, old).unwrap();
        let graph = FabricGraph::open(dir.path()).unwrap();
        graph_artifact_digest(&graph).unwrap();
        fs::write(&evidence_path, new).unwrap();
        if graph_artifact_digest(&graph).is_ok() {
            vouched_for_new_bytes += 1;
        }
    }
    assert_eq!(
        vouched_for_new_bytes, 0,
        "{vouched_for_new_bytes} of {ROUNDS} rewrites were vouched for"
    );
}

#[cfg(unix)]
#[test]
fn graph_digest_keeps_the_exact_open_file_across_atomic_path_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "digest-snapshot".into(),
            num_vertices: 1,
            estimated_edges: 0,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("digest-snapshot-root");
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                root,
                None,
                HierarchyKind::Compute,
                0,
                0,
                "digest-snapshot-root",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    let vertex_id = VertexId::from_path("semantic-old");
    builder
        .add_vertex(
            vertex_id,
            VertexAttrs::new(NodeType::ComputeNic, "semantic-old").with_parent_id(root),
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();

    let graph = FabricGraph::open(dir.path()).unwrap();
    assert_eq!(graph.vertex(0).unwrap().path(), "semantic-old");
    let open_digest = graph_artifact_digest(&graph).unwrap();

    let replacement = dir.path().join("replacement.tmp");
    fs::write(&replacement, b"semantic-new\n").unwrap();
    fs::rename(&replacement, dir.path().join("vertices/paths.txt")).unwrap();

    assert_eq!(graph.vertex(0).unwrap().path(), "semantic-old");
    assert_eq!(
        graph_artifact_digest(&graph).unwrap(),
        open_digest,
        "an atomic path replacement must not retarget an open GraphIR receipt"
    );
    // A fresh open reads the replacement, whose path no longer derives the
    // persisted vertex ID (RT-ARCH-775), so it is refused rather than served.
    match FabricGraph::open(dir.path()) {
        Err(fabric_graph::GraphError::PhysicalIdentityMismatch { name, .. }) => {
            assert_eq!(name, "semantic-new")
        }
        Err(other) => panic!("expected a vertex identity mismatch, got {other}"),
        Ok(_) => panic!("a replaced vertex path must not reopen"),
    }
}

#[cfg(unix)]
#[test]
fn graph_digest_rejects_symlink_artifacts() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "digest-symlink".into(),
            num_vertices: 0,
            estimated_edges: 0,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("digest-symlink-root");
    builder
        .set_typed_identity(
            vec![HierarchyNodeSpec::new(
                root,
                None,
                HierarchyKind::Datacenter,
                0,
                0,
                "digest-symlink-root",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    let external = tempfile::NamedTempFile::new().unwrap();
    symlink(external.path(), dir.path().join("unexpected-link.bin")).unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    assert!(matches!(
        graph_artifact_digest(&graph),
        Err(DigestError::UnsupportedGraphArtifact { .. })
    ));
}

#[test]
fn scalable_digest_paths_forbid_whole_model_and_whole_file_reads() {
    let source = include_str!("../src/digest.rs");
    let production = source
        .split("#[cfg(test)]")
        .next()
        .expect("digest implementation has a production section");

    // RT-ARCH-775: FabricDef identity has one encoder, the strict canonical
    // writer; the hand-written V2 adapters and their Value detours are gone.
    assert!(production.contains("fn write_fabric_def<W: Write>("));
    assert!(production.contains("canonical_json::"));
    for forbidden in [
        "serde_json::to_value(",
        "pub fn fabric_def_digest(",
        "serde_json::to_vec",
        "let mut normalized: FabricDef",
        "fs::read(",
    ] {
        assert!(
            !production.contains(forbidden),
            "production digest code must not contain {forbidden}"
        );
    }
    assert!(!source.contains("impl CanonicalFabricJson"));

    let streaming_helper = production
        .split_once("fn streaming_typed_json_digest")
        .expect("streaming typed digest helper")
        .1
        .split_once("\n}\n")
        .expect("end of streaming typed digest helper")
        .0;
    assert!(
        streaming_helper.contains("Sha256Writer")
            && streaming_helper.contains("RejectNonFiniteJson(value)"),
        "streaming identities must reject non-finite numbers while writing directly to SHA-256"
    );
    assert!(
        !streaming_helper.contains("serde_json::Value")
            && !streaming_helper.contains("canonical_json_bytes")
            && !streaming_helper.contains("Vec<u8>")
            && !streaming_helper.contains("to_vec("),
        "the finite-number guard must not turn streaming identities into whole-value buffers"
    );

    let graph_snapshot = include_str!("../../fabric-graph/src/artifact_snapshot.rs");
    assert!(graph_snapshot.contains("DIGEST_BUFFER_BYTES: usize = 64 * 1024"));
    let graph_digest = production
        .split_once("pub fn graph_artifact_digest(")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    assert!(graph_digest.contains(
        "graph_artifact_snapshot_digest(graph.artifact_dir(), graph.artifact_snapshot())"
    ));
    let snapshot_digest = production
        .split_once("pub fn graph_artifact_snapshot_digest(")
        .unwrap()
        .1
        .split_once("\n}\n")
        .unwrap()
        .0;
    assert!(snapshot_digest.contains("for snapshot_entry in snapshot.entries()"));
    assert!(snapshot_digest.contains(".sha256_digest()"));
}

#[test]
fn internal_topology_is_bound_into_source_digests() {
    let mut fabric = FabricDef::new("internal-topology-digest");
    let before = fabric_trust::fabric_def_identity(&fabric).unwrap();
    fabric.internal_topology = Some(Default::default());
    let after = fabric_trust::fabric_def_identity(&fabric).unwrap();
    assert_ne!(before, after);
    let reordered = serde_json::from_value(serde_json::to_value(&fabric).unwrap()).unwrap();
    assert_eq!(
        after,
        fabric_trust::fabric_def_identity(&reordered).unwrap()
    );
}

/// RT-ARCH-073: standalone FabricDef identities carry an explicit digest
/// schema tag and are verified only under that one schema.
mod fabric_def_identity {
    use super::*;
    use fabric_trust::{
        fabric_def_identity, verify_fabric_def_identity, FabricDefIdentity, FabricDefIdentityError,
        TrustDigestAlgorithm, FABRIC_DEF_DIGEST_TAG,
    };

    fn fabric() -> FabricDef {
        FabricDef {
            name: "identity".into(),
            connections: vec![connection("a", "b", 2)],
            ..FabricDef::default()
        }
    }

    #[test]
    fn identities_are_self_describing_and_round_trip() {
        let fabric = fabric();
        let identity = fabric_def_identity(&fabric).unwrap();
        assert_eq!(FABRIC_DEF_DIGEST_TAG, "computwin.fabric-def-digest.v1");
        assert_eq!(identity.algorithm(), TrustDigestAlgorithm::Sha256);
        let bare = identity.bare_digest();
        let text = identity.to_string();
        assert_eq!(text, format!("computwin.fabric-def-digest.v1:{bare}"));
        assert_eq!(text.parse::<FabricDefIdentity>().unwrap(), identity);
        let json = serde_json::to_string(&identity).unwrap();
        assert_eq!(json, format!("\"{text}\""));
        assert_eq!(
            serde_json::from_str::<FabricDefIdentity>(&json).unwrap(),
            identity
        );
        verify_fabric_def_identity(&fabric, &identity).unwrap();
    }

    #[test]
    fn the_digest_schema_is_v1_and_any_other_is_rejected_with_the_common_message() {
        let hex = "a".repeat(64);
        // One schema is accepted; any other is refused naming the schema found and the schema
        // accepted.
        for schema in [
            "computwin.fabric-def-digest.v2",
            "computwin.fabric-def-digest.v0",
            "racktwin.fabric-def-digest.v1",
            "racktwin.fabric-def.v1",
            // The document format tag is not an identity tag (RT-ARCH-766).
            "computwin.fabric-def.v1",
        ] {
            match format!("{schema}:sha256:{hex}").parse::<FabricDefIdentity>() {
                Err(error @ FabricDefIdentityError::UnsupportedSchema { .. }) => {
                    assert_eq!(
                        error,
                        FabricDefIdentityError::UnsupportedSchema {
                            found: schema.to_owned()
                        }
                    );
                    assert_eq!(
                        error.to_string(),
                        format!(
                            "unsupported FabricDef digest format: found {schema}, accepted \
                             computwin.fabric-def-digest.v1"
                        )
                    );
                }
                other => panic!("{schema}: {other:?}"),
            }
        }
        format!("computwin.fabric-def-digest.v1:sha256:{hex}")
            .parse::<FabricDefIdentity>()
            .unwrap();
        // A bare digest carries no schema; it must not be guessed.
        assert!(matches!(
            format!("sha256:{hex}").parse::<FabricDefIdentity>(),
            Err(FabricDefIdentityError::Malformed { .. })
        ));
        assert!(matches!(
            format!("computwin.fabric-def-digest.v1:sha512:{hex}").parse::<FabricDefIdentity>(),
            Err(FabricDefIdentityError::UnsupportedAlgorithm { algorithm }) if algorithm == "sha512"
        ));
        for bad in [
            format!("computwin.fabric-def-digest.v1:sha256:{}", "A".repeat(64)),
            format!("computwin.fabric-def-digest.v1:sha256:{}", "a".repeat(63)),
            "computwin.fabric-def-digest.v1:sha256".to_string(),
        ] {
            assert!(
                matches!(
                    bad.parse::<FabricDefIdentity>(),
                    Err(FabricDefIdentityError::Malformed { .. })
                ),
                "{bad}"
            );
        }
        assert!(serde_json::from_str::<FabricDefIdentity>(&format!("\"sha256:{hex}\"")).is_err());
    }

    #[test]
    fn verification_never_accepts_another_digest_or_another_tag() {
        let fabric = fabric();
        let current = fabric_def_identity(&fabric).unwrap();
        // Another digest under the one schema is a mismatch.
        let forged: FabricDefIdentity =
            format!("computwin.fabric-def-digest.v1:sha256:{}", "b".repeat(64))
                .parse()
                .unwrap();
        assert!(matches!(
            verify_fabric_def_identity(&fabric, &forged),
            Err(FabricDefIdentityError::Mismatch { .. })
        ));
        // The same digest relabelled with another tag does not parse.
        for tag in [
            "computwin.fabric-def-digest.v2",
            "computwin.fabric-def.v1",
            "racktwin.fabric-def.v1",
            "racktwin.fabric-def-digest.v1",
        ] {
            assert!(format!("{tag}:{}", current.bare_digest())
                .parse::<FabricDefIdentity>()
                .is_err());
        }
        // Cross-design substitution fails.
        let mut other = fabric.clone();
        other.name = "other-design".into();
        assert!(matches!(
            verify_fabric_def_identity(&other, &current),
            Err(FabricDefIdentityError::Mismatch { .. })
        ));
    }
}

fn one_rack_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("rack-envelope");
    fabric.racks.push(RackDef {
        id: "hall/rack".into(),
        row: None,
        position: None,
        position_3d: Some(PositionDef {
            x: 1.0,
            y: 0.0,
            z: 2.4,
        }),
        rack_type: "rack".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    fabric
}

/// RT-ARCH-766 (766-17): the identity binds installed transceiver capacity in
/// exact bit/s; the whole-Gbps field never reaches the stream.
#[test]
fn fabric_def_identity_binds_capacity_bps() {
    use fabric_trust::{fabric_def_canonical_json, fabric_def_identity};
    let with = |capacity_bps: u64| {
        let mut fabric = one_rack_fabric();
        fabric.transceivers.push(fabric_model::TransceiverDef {
            id: "optic".into(),
            catalog_ref: None,
            form_factor: Some("SFP".into()),
            capacity_bps,
            bind_port: "d/p0".into(),
            connector_ids: vec!["d/p0".into()],
            connector_types: vec!["LcDuplex".into()],
            connector_lane_ports: vec![],
            device_path: None,
            port_index: None,
            port_label: None,
            part: None,
        });
        fabric
    };
    let (fast, slow) = (with(2_500_000_000), with(2_000_000_000));
    assert_ne!(
        fabric_def_identity(&fast).unwrap(),
        fabric_def_identity(&slow).unwrap()
    );
    let stream = String::from_utf8(fabric_def_canonical_json(&fast).unwrap()).unwrap();
    assert!(stream.contains(r#""capacity_bps":2500000000"#), "{stream}");
    assert!(!stream.contains("capacity_gbps"), "{stream}");
}

/// RT-ARCH-754: the authored rack envelope enters the FabricDef identity
/// sparsely, so envelope-free fabrics keep their digest bytes.
#[test]
fn fabric_digest_binds_sparse_rack_envelope() {
    const PLAIN: &str = "computwin.fabric-def-digest.v1:sha256:717ceaaa37735ee0bdaba7facabbc442069772aae010ac2c60a98899245b45ee";
    let digest = |fabric: &FabricDef| {
        fabric_trust::fabric_def_identity(fabric)
            .unwrap()
            .to_string()
    };
    let plain = one_rack_fabric();
    assert_eq!(digest(&plain), PLAIN);

    let dimension = |value: u64| std::num::NonZeroU64::new(value).unwrap();
    let with = |width, depth, height| {
        let mut fabric = one_rack_fabric();
        fabric.racks[0].envelope_mm = Some(RackEnvelopeMm {
            width_mm: dimension(width),
            depth_mm: dimension(depth),
            height_mm: dimension(height),
        });
        digest(&fabric)
    };
    let enveloped = with(600, 1000, 2000);
    assert_ne!(enveloped, PLAIN);
    for changed in [
        with(601, 1000, 2000),
        with(600, 1001, 2000),
        with(600, 1000, 2001),
    ] {
        assert_ne!(changed, enveloped);
    }
}

/// RT-ARCH-775 guard: the connector catalog's canonical bytes are persisted
/// in GraphIR connector evidence, so moving the writer must not change them.
#[test]
fn connector_catalog_canonical_bytes_are_unchanged() {
    use sha2::{Digest, Sha256};
    let bytes = fabric_trust::connector_catalog_canonical_json(&default_connector_catalog())
        .expect("the built-in catalog encodes");
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        "c6ea4ce86d1a008a69740d88f9e4c67d02839bb136152c1caa87584d39379214"
    );
}

/// RT-ARCH-775: the FabricDef identity is the SHA-256 of the canonical JSON of
/// the persisted FabricDef plus `$digest_domain` and `schema_version`.
mod fabric_def_identity_canonical_json {
    use super::*;
    use fabric_trust::{
        fabric_def_canonical_json, fabric_def_identity, verify_fabric_def_identity,
        FABRIC_DEF_DIGEST_DOMAIN,
    };
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed};
    use serde_json::Value;
    use sha2::{Digest, Sha256};

    /// The `schema_version` member of the canonical JSON.
    const SCHEMA_VERSION: u32 = 1;

    /// Persisted members that serde omits when empty or default; the sparse
    /// fixture has one entry in each.
    const SPARSE_FAMILIES: &[&str] = &[
        "auxiliary_switch_kinds",
        "binary_cable_position_maps",
        "cable_assemblies",
        "cable_route_assignments",
        "component_omissions",
        "component_stand_ins",
        "dedicated_leaf_row_ordinals",
        "device_geometry",
        "device_hardware_facts",
        "device_rack_placements",
        "facility",
        "end_faces",
        "internal_topology",
        "power_network",
        "rack_elevation_absences",
        "rack_equipment",
        "required_reachability_domains",
        "source_origins",
        "switch_tiers",
        "topology_scopes",
    ];

    fn fixture_value(name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/fabric-def-v1")
            .join(format!("{name}.fabric.json"));
        let text = fs::read_to_string(&path).unwrap();
        let fabric: FabricDef = serde_json::from_str(&text).unwrap();
        assert_eq!(
            serde_json::to_string_pretty(&fabric).unwrap() + "\n",
            text,
            "{} is not the exact persisted serde form",
            path.display()
        );
        serde_json::from_str(&text).unwrap()
    }

    fn fabric_of(value: &Value) -> FabricDef {
        serde_json::from_value(value.clone()).unwrap()
    }

    /// The identity's definition: sorted `Value` canonicalization.
    fn value_path_bytes(fabric: &FabricDef) -> Vec<u8> {
        let mut value = serde_json::to_value(fabric).unwrap();
        let object = value.as_object_mut().unwrap();
        object.insert("$digest_domain".into(), FABRIC_DEF_DIGEST_DOMAIN.into());
        object.insert("schema_version".into(), SCHEMA_VERSION.into());
        serde_json::to_vec(&value).unwrap()
    }

    fn value_path_hex(fabric: &FabricDef) -> String {
        format!("{:x}", Sha256::digest(value_path_bytes(fabric)))
    }

    /// Both fixtures, plus each sparse family removed from the sparse fixture
    /// and added alone to the compatibility fixture.
    fn corpus() -> Vec<(String, FabricDef)> {
        let compatibility = fixture_value("compatibility");
        let sparse = fixture_value("sparse-families");
        let mut corpus = vec![
            ("compatibility".to_string(), fabric_of(&compatibility)),
            ("sparse-families".to_string(), fabric_of(&sparse)),
        ];
        for family in SPARSE_FAMILIES {
            let mut without = sparse.clone();
            without.as_object_mut().unwrap().remove(*family);
            corpus.push((format!("sparse without {family}"), fabric_of(&without)));
            let mut with = compatibility.clone();
            with[*family] = sparse[*family].clone();
            corpus.push((format!("compatibility with {family}"), fabric_of(&with)));
        }
        corpus
    }

    #[test]
    fn identity_hashes_sorted_value_canonicalization() {
        for (label, fabric) in corpus() {
            assert_eq!(
                fabric_def_identity(&fabric).unwrap().hex(),
                value_path_hex(&fabric),
                "{label}"
            );
        }
    }

    #[test]
    fn identity_survives_persistence_round_trip_with_recorded_hierarchy() {
        let mut fabric = fabric_of(&fixture_value("compatibility"));
        fabric.graph_hierarchy.clear();
        fabric.hierarchy_node_kinds.clear();
        fabric.record_graph_hierarchy_node("rack0".into(), "rack0".into(), None, NodeKind::Rack);
        assert!(!fabric.hierarchy_node_kinds.is_empty());
        let reloaded: FabricDef =
            serde_json::from_slice(&serde_json::to_vec(&fabric).unwrap()).unwrap();
        assert!(reloaded.hierarchy_node_kinds.is_empty());
        assert_eq!(
            fabric_def_identity(&fabric).unwrap(),
            fabric_def_identity(&reloaded).unwrap()
        );
    }

    #[test]
    fn identity_excludes_runtime_caches_and_binds_graph_hierarchy() {
        let fabric = fabric_of(&fixture_value("sparse-families"));
        let identity = fabric_def_identity(&fabric).unwrap();
        let mut cached = fabric.clone();
        cached.rebuild_components();
        cached
            .hierarchy_node_kinds
            .insert("elsewhere".into(), NodeKind::Rack);
        assert_eq!(fabric_def_identity(&cached).unwrap(), identity);
        let mut reordered = fabric.clone();
        reordered.graph_hierarchy[0].traversal_order += 1;
        assert_ne!(fabric_def_identity(&reordered).unwrap(), identity);
    }

    #[test]
    fn identity_rejects_non_finite_floats() {
        let fabric = fabric_of(&fixture_value("compatibility"));
        let mut pathway = fabric.clone();
        pathway.pathways[0].max_fill_ratio = Some(f64::NAN);
        let mut module = fabric.clone();
        module.panels[0].modules[0].unit_price = Some(f64::INFINITY);
        let mut rack = fabric;
        rack.racks[0].position_3d.as_mut().unwrap().x = f64::NAN;
        for (label, bad) in [("pathway", pathway), ("module", module), ("rack", rack)] {
            let error = fabric_def_identity(&bad).expect_err(label);
            assert!(error.to_string().contains("non-finite"), "{label}: {error}");
        }
    }

    #[test]
    fn identity_distinguishes_adjacent_f64_and_round_trips_exactly() {
        const EXACT: f64 = 51.248178375505404;
        let mut fabric = fabric_of(&fixture_value("compatibility"));
        fabric.connectors[0].length_m = Some(EXACT);
        let exact = fabric_def_identity(&fabric).unwrap();
        let mut adjacent = fabric.clone();
        adjacent.connectors[0].length_m = Some(f64::from_bits(EXACT.to_bits() + 1));
        assert_ne!(fabric_def_identity(&adjacent).unwrap(), exact);
        let reloaded: FabricDef =
            serde_json::from_slice(&serde_json::to_vec_pretty(&fabric).unwrap()).unwrap();
        assert_eq!(fabric_def_identity(&reloaded).unwrap(), exact);
    }

    #[test]
    fn identity_is_sha256_of_its_canonical_bytes() {
        for (label, fabric) in corpus() {
            let bytes = fabric_def_canonical_json(&fabric).unwrap();
            assert_eq!(bytes, value_path_bytes(&fabric), "{label}");
            let identity = fabric_def_identity(&fabric).unwrap();
            assert_eq!(identity.hex(), format!("{:x}", Sha256::digest(&bytes)));
            assert_eq!(
                identity.to_string(),
                format!("computwin.fabric-def-digest.v1:sha256:{}", identity.hex())
            );
            assert_eq!(
                identity
                    .to_string()
                    .parse::<fabric_trust::FabricDefIdentity>()
                    .unwrap(),
                identity
            );
            verify_fabric_def_identity(&fabric, &identity).unwrap();
        }
    }

    fn finite() -> impl Strategy<Value = f64> {
        any::<f64>().prop_filter("finite", |value| value.is_finite())
    }

    proptest! {
        #![proptest_config(Config {
            cases: 64,
            rng_seed: RngSeed::Fixed(0x775_6),
            failure_persistence: None,
            ..Config::default()
        })]

        #[test]
        fn identity_matches_value_path_for_generated_fabrics(
            sparse in any::<bool>(),
            reset in prop::collection::vec(any::<bool>(), SPARSE_FAMILIES.len()),
            floats in prop::collection::vec(finite(), 6),
            name in ".{0,8}",
            cable in ".{0,8}",
            domain in ".{0,8}",
            device in ".{0,8}",
        ) {
            let mut value = fixture_value(if sparse { "sparse-families" } else { "compatibility" });
            for (family, reset) in SPARSE_FAMILIES.iter().zip(&reset) {
                if *reset {
                    value.as_object_mut().unwrap().remove(*family);
                }
            }
            let mut fabric = fabric_of(&value);
            fabric.connectors[0].length_m = Some(floats[0]);
            let position = fabric.racks[0].position_3d.as_mut().unwrap();
            position.x = floats[1];
            position.y = floats[2];
            position.z = floats[3];
            fabric.pathways[0].max_fill_ratio = Some(floats[4]);
            fabric.panels[0].modules[0].unit_price = Some(floats[5]);
            fabric.name = name;
            fabric.connections[0].cable_name = Some(cable);
            if let Some(members) = fabric.required_reachability_domains.pop_first() {
                fabric.required_reachability_domains.insert(domain, members.1);
            }
            if let Some(facts) = fabric.device_hardware_facts.pop_first() {
                fabric.device_hardware_facts.insert(device, facts.1);
            }
            prop_assert_eq!(
                fabric_def_canonical_json(&fabric).unwrap(),
                value_path_bytes(&fabric)
            );
        }
    }
}

/// RT-ARCH-775: known-answer vectors pin the FabricDef identity. Each
/// `.canonical.json` was cross-checked byte for byte against an independent
/// canonicalizer before it was committed.
#[test]
fn fabric_def_identity_known_answer_vectors() {
    use fabric_trust::{fabric_def_canonical_json, fabric_def_identity};
    use sha2::{Digest, Sha256};
    const VECTORS: [(&str, &str); 5] = [
        (
            "minimal",
            "b35c0600f55cceaa69bd7544c29c9748103a336b9dc38f475bf8072576b52c32",
        ),
        (
            "floats-and-strings",
            "71c58fc475f833af853c6920786e9a4d969cc9bee4517e63ba2817d56ede33fd",
        ),
        (
            "sparse-families",
            "74e636947526be2649502c7c775f3e6d245df8fbaa403936db9aa8a93c92a35a",
        ),
        (
            "empty-vs-absent",
            "7d7c83b8cc51b61da775db786fb2907b8c1f33be55cce2b29f7f5c013e48129f",
        ),
        (
            "compatibility",
            "05d2075bd806db1532c107ec9d435f93ffa3e797ec21e759e08db4d9d4cf6c5f",
        ),
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fabric-def-v1");
    let load = |name: &str| -> (FabricDef, serde_json::Value) {
        let text = fs::read_to_string(dir.join(format!("{name}.fabric.json"))).unwrap();
        (
            serde_json::from_str(&text).unwrap(),
            serde_json::from_str(&text).unwrap(),
        )
    };
    for (name, hex) in VECTORS {
        let (fabric, value) = load(name);
        assert_eq!(
            serde_json::to_value(&fabric).unwrap(),
            value,
            "{name}.fabric.json is not the exact persisted form"
        );
        let canonical = fs::read(dir.join(format!("{name}.canonical.json"))).unwrap();
        assert!(
            fabric_def_canonical_json(&fabric).unwrap() == canonical,
            "{name}: canonical bytes changed"
        );
        assert_eq!(format!("{:x}", Sha256::digest(&canonical)), hex, "{name}");
        assert_eq!(
            fabric_def_identity(&fabric).unwrap().to_string(),
            format!("computwin.fabric-def-digest.v1:sha256:{hex}"),
            "{name}"
        );
    }

    // empty-vs-absent differs from minimal only by its Option members, which
    // are bound when present even when empty.
    let (_, minimal) = load("minimal");
    let (_, mut empty) = load("empty-vs-absent");
    for member in ["facility", "internal_topology", "source_origins"] {
        assert!(
            empty.as_object_mut().unwrap().remove(member).is_some(),
            "{member}"
        );
    }
    assert_eq!(empty, minimal);

    // Empty map families written as `{}` are skipped by serde, so they do not
    // change the identity.
    let (fabric, mut value) = load("minimal");
    for family in [
        "device_hardware_facts",
        "component_stand_ins",
        "topology_scopes",
    ] {
        value[family] = serde_json::json!({});
    }
    let with_empty_maps: FabricDef = serde_json::from_value(value).unwrap();
    assert_eq!(
        fabric_def_identity(&with_empty_maps).unwrap(),
        fabric_def_identity(&fabric).unwrap()
    );
}
