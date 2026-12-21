//! RT177 logical-plane ordinal encoding and source-free reopen.
use fabric_graph::builder::GraphScratchPlanner;
use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec,
    ReachabilityScopeContract, TopologyMetadata,
};
fn metadata() -> TopologyMetadata {
    TopologyMetadata {
        name: "ordinal-test".into(),
        num_vertices: 0,
        estimated_edges: 0,
    }
}
fn rows() -> Vec<HierarchyNodeSpec> {
    [Some(0), Some(17), None, Some(u32::MAX)]
        .into_iter()
        .enumerate()
        .map(|(i, ordinal)| {
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(&format!("opaque-{i}")),
                None,
                HierarchyKind::Plane,
                i as u32,
                i as u32,
                "misleading-999",
            )
            .with_logical_plane_ordinal(ordinal)
        })
        .collect()
}
fn build() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(dir.path(), metadata(), 0).unwrap();
    builder
        .set_typed_identity(rows(), ReachabilityScopeContract::Global)
        .unwrap();
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    dir
}
#[test]
fn source_free_reopen_preserves_optional_ordinal_and_little_endian_bytes() {
    let dir = build();
    let graph = FabricGraph::open(dir.path()).unwrap();
    for row in rows() {
        assert_eq!(
            graph
                .hierarchy_node(row.id)
                .unwrap()
                .unwrap()
                .logical_plane_ordinal(),
            row.logical_plane_ordinal
        );
    }
    assert_eq!(
        std::fs::read(dir.path().join("identity/logical_plane_ordinals.bin")).unwrap(),
        [
            1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 17, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0,
            255, 255, 255, 255
        ]
    );
}
#[test]
fn malformed_ordinal_sidecars_fail_closed() {
    for case in 0..6 {
        let dir = build();
        let path = dir.path().join("identity/logical_plane_ordinals.bin");
        let mut bytes = std::fs::read(&path).unwrap();
        match case {
            0 => bytes[0] = 2,
            1 => bytes[16 + 4] = 1,
            2 => {
                bytes.pop();
            }
            3 => bytes.push(0),
            4 => bytes.truncate(24),
            5 => {
                std::fs::remove_file(&path).unwrap();
            }
            _ => unreachable!(),
        }
        if case != 5 {
            std::fs::write(path, bytes).unwrap();
        }
        assert!(
            FabricGraph::open(dir.path()).is_err(),
            "malformed case {case}"
        );
    }
    // A consistent kind change (bytes and identity/kinds.json together) that
    // makes ordinal-carrying row 0 a Hall must fail on the ordinal rule, not
    // on the kind table (RT-ARCH-779).
    let dir = build();
    std::fs::write(
        dir.path().join("identity/kinds.json"),
        concat!(
            r#"{"schema":"computwin.graphir.kinds.v1","vertex_kinds":[],"#,
            r#""hierarchy_kinds":[{"name":"hall","flags":[]},{"name":"plane","flags":[]}]}"#
        ),
    )
    .unwrap();
    let path = dir.path().join("identity/hierarchy.bin");
    let mut bytes = std::fs::read(&path).unwrap();
    for (row, chunk) in bytes.chunks_exact_mut(24).enumerate() {
        chunk[12] = u8::from(row != 0);
    }
    std::fs::write(path, bytes).unwrap();
    let error = FabricGraph::open(dir.path())
        .err()
        .expect("ordinal on a Hall")
        .to_string();
    assert!(
        error.contains("logical plane ordinal is only valid on Plane hierarchy nodes"),
        "{error}"
    );
}
#[test]
fn coupled_row_reordering_preserves_identity_relation() {
    let dir = build();
    for (name, width) in [("hierarchy.bin", 24), ("logical_plane_ordinals.bin", 8)] {
        let path = dir.path().join("identity").join(name);
        let bytes = std::fs::read(&path).unwrap();
        let reordered: Vec<_> = bytes.chunks_exact(width).rev().flatten().copied().collect();
        std::fs::write(path, reordered).unwrap();
    }
    let graph = FabricGraph::open(dir.path()).unwrap();
    for row in rows() {
        assert_eq!(
            graph
                .hierarchy_node(row.id)
                .unwrap()
                .unwrap()
                .logical_plane_ordinal(),
            row.logical_plane_ordinal
        );
    }
}
#[test]
fn writer_and_scratch_planner_reject_non_plane_ordinals() {
    let mut invalid = rows();
    invalid[0].kind = HierarchyKind::Hall.into();
    let dir = tempfile::tempdir().unwrap();
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(dir.path(), metadata(), 0).unwrap();
    assert!(builder
        .set_typed_identity(invalid.clone(), ReachabilityScopeContract::Global)
        .is_err());
    assert!(!dir.path().join("meta.json").exists());
    let mut planner = GraphScratchPlanner::new(metadata(), 0, u64::MAX).unwrap();
    assert!(planner
        .set_typed_identity(invalid, ReachabilityScopeContract::Global)
        .is_err());
}
