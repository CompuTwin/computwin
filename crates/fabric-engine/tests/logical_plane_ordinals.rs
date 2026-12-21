//! RT177: source-model ordinal authority survives native GraphIR lowering.
#![cfg(feature = "graph-lowering")]
use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, ReachabilityScopeContract, TopologyMetadata,
};
use fabric_model::{schema::NodeKind, FabricDef, GraphHierarchyNodeDef};

fn model() -> FabricDef {
    let mut fabric = FabricDef::new("opaque-ordinal-authority");
    for (path, parent, kind, sibling, ordinal) in [
        ("owner-a", None, NodeKind::Hall, 0, None),
        ("label-999", Some("owner-a"), NodeKind::Plane, 0, Some(17)),
        ("label-42", Some("owner-a"), NodeKind::Plane, 1, Some(0)),
        ("unknown", Some("owner-a"), NodeKind::Plane, 2, None),
        (
            "largest",
            Some("owner-a"),
            NodeKind::Plane,
            3,
            Some(u32::MAX),
        ),
        ("owner-b", None, NodeKind::Hall, 1, None),
        ("repeated", Some("owner-b"), NodeKind::Plane, 0, Some(0)),
    ] {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: path.into(),
            path: path.into(),
            parent_path: parent.map(Into::into),
            kind,
            sibling_order: sibling,
            traversal_order: fabric.graph_hierarchy.len() as u32,
            logical_plane_ordinal: ordinal,
        });
    }
    fabric
}

fn build(fabric: &FabricDef) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    builder.finish().unwrap();
    FabricGraph::open(dir.path()).unwrap();
    dir
}

#[test]
fn persisted_plane_ordinals_are_explicit_source_facts() {
    let fabric = model();
    let dir = build(&fabric);
    let path = dir.path().join("identity/logical_plane_ordinals.bin");
    assert!(
        path.exists(),
        "RT177: successful GraphIR build/open lost explicit source plane ordinals"
    );
    let expected: Vec<_> = fabric
        .graph_hierarchy
        .iter()
        .flat_map(|node| {
            let words = [
                u32::from(node.logical_plane_ordinal.is_some()),
                node.logical_plane_ordinal.unwrap_or(0),
            ];
            words.into_iter().flat_map(u32::to_le_bytes)
        })
        .collect();
    assert_eq!(std::fs::read(path).unwrap(), expected);
}

fn unverified<T>(value: T) -> fabric_model::Unverified<T> {
    fabric_model::Unverified::new(
        value,
        fabric_model::Provenance::with_source("rt177", "independent model"),
    )
}

#[test]
fn independent_model_rejects_rehashed_ordinal_and_hierarchy_forgeries() {
    let fabric = model();
    // Generated admission proves model facts only; it does not claim captured
    // native-source refinement for the currently unsupported Plane family.
    let root = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::logical_plane_ordinals::checked_connector_catalog(),
        unverified(fabric.clone()),
    )
    .unwrap();
    let good = build(&fabric);
    let graph = FabricGraph::open(good.path()).unwrap();
    let good_hash = fabric_trust::graph_artifact_digest(&graph).unwrap();
    fabric_trust::validate_lower_graph(&root, unverified(graph)).unwrap();
    for case in [
        "wrong-known",
        "known-to-unknown",
        "unknown-to-known",
        "swap-ordinals",
        "wrong-kind",
        "wrong-parent",
        "missing-id",
        "extra-id",
        "downgrade",
    ] {
        let dir = build(&fabric);
        let ordinal_path = dir.path().join("identity/logical_plane_ordinals.bin");
        let hierarchy_path = dir.path().join("identity/hierarchy.bin");
        if case == "extra-id" {
            let mut extra = fabric.clone();
            let mut node = extra.graph_hierarchy[6].clone();
            node.path = "extra".into();
            node.local_id = "extra".into();
            node.sibling_order = 1;
            node.traversal_order = 7;
            extra.graph_hierarchy.push(node);
            let extra_dir = build(&extra);
            let graph = FabricGraph::open(extra_dir.path()).unwrap();
            assert!(fabric_trust::validate_lower_graph(&root, unverified(graph)).is_err());
            continue;
        }
        if case == "downgrade" {
            std::fs::remove_file(&ordinal_path).unwrap();
            // A format-6 graph predates the format-9 switch-tier evidence.
            for file in fabric_graph::SWITCH_TIER_EVIDENCE_FILES {
                std::fs::remove_file(dir.path().join(file)).unwrap();
            }
            let path = dir.path().join("meta.json");
            let meta = std::fs::read_to_string(&path).unwrap();
            let current = format!(
                "\"version\": {}",
                fabric_graph::CURRENT_GRAPH_FORMAT_VERSION
            );
            assert!(meta.contains(&current));
            std::fs::write(path, meta.replace(&current, "\"version\": 6")).unwrap();
        } else if case == "wrong-parent" {
            // Reparent the last Plane as a new root, with valid canonical order.
            let mut bytes = std::fs::read(&hierarchy_path).unwrap();
            bytes[6 * 24 + 8..6 * 24 + 12].copy_from_slice(&u32::MAX.to_le_bytes());
            bytes[6 * 24 + 16..6 * 24 + 20].copy_from_slice(&2u32.to_le_bytes());
            std::fs::write(&hierarchy_path, bytes).unwrap();
        } else if case == "wrong-kind" || case == "missing-id" {
            let mut bytes = std::fs::read(&hierarchy_path).unwrap();
            if case == "wrong-kind" {
                // Kind bytes index identity/kinds.json ([hall, plane], RT-ARCH-779):
                // turn the ordinal-free Plane row 3 into a Hall. The table
                // stays valid, so only lower validation can catch it.
                assert!(std::fs::read_to_string(dir.path().join("identity/kinds.json"))
                    .unwrap()
                    .contains(r#""hierarchy_kinds":[{"name":"hall","flags":[]},{"name":"plane","flags":[]}]"#));
                bytes[3 * 24 + 12] = 0;
            } else {
                bytes[3 * 24..3 * 24 + 8].copy_from_slice(
                    &fabric_graph::HierarchyNodeId::from_stable_name("replacement")
                        .raw()
                        .to_le_bytes(),
                );
            }
            std::fs::write(&hierarchy_path, bytes).unwrap();
        } else {
            let mut bytes = std::fs::read(&ordinal_path).unwrap();
            match case {
                "wrong-known" => bytes[12..16].copy_from_slice(&19u32.to_le_bytes()),
                "known-to-unknown" => bytes[8..16].fill(0),
                "unknown-to-known" => bytes[24..28].copy_from_slice(&1u32.to_le_bytes()),
                "swap-ordinals" => {
                    let a = bytes[8..16].to_vec();
                    let b = bytes[16..24].to_vec();
                    bytes[8..16].copy_from_slice(&b);
                    bytes[16..24].copy_from_slice(&a);
                }
                _ => unreachable!(),
            }
            std::fs::write(&ordinal_path, bytes).unwrap();
        }
        if case == "downgrade" {
            // Every graph format before the current one is rejected at open.
            assert!(FabricGraph::open(dir.path()).is_err(), "{case}");
            continue;
        }
        let graph = FabricGraph::open(dir.path())
            .unwrap_or_else(|e| panic!("valid format case {case}: {e}"));
        let forged_hash = fabric_trust::graph_artifact_digest(&graph).unwrap();
        assert_ne!(
            good_hash, forged_hash,
            "sidecar bytes must enter artifact commitment"
        );
        // This mint operation computes a fresh commitment over the forged bytes.
        // No stale digest can explain rejection against the unchanged root.
        let error = fabric_trust::validate_lower_graph(&root, unverified(graph))
            .err()
            .unwrap_or_else(|| panic!("accepted {case}"));
        assert!(
            matches!(&error, fabric_trust::LowerValidationError::Unmet(obligations) if obligations.iter().any(|u| matches!(u, fabric_trust::Unmet::HierarchyMismatch { .. }))),
            "{case}: {error}"
        );
    }
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
