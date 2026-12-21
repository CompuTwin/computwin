//! RT-ARCH-099 typed topology-scope kinds: persistence, source-free
//! reopen and fail-closed corruption.
use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId, HierarchyNodeSpec,
    ReachabilityScopeContract, TopologyMetadata,
};

/// Packed `identity/hierarchy.bin` row width and the `kind` byte offset.
const ROW_BYTES: usize = 24;
const KIND_OFFSET: usize = 12;

fn id(name: &str) -> HierarchyNodeId {
    HierarchyNodeId::from_stable_name(name)
}

/// Hall > physical Row > {DragonflyGroup, HypercubeNode, TorusGroup > TorusNode}.
/// Labels deliberately lie about the kinds (a group spelled `ROW_0`, a
/// physical row spelled `GROUP_9`) so no reader can recover them from names.
fn rows() -> Vec<(
    &'static str,
    Option<&'static str>,
    HierarchyKind,
    &'static str,
)> {
    vec![
        ("hall", None, HierarchyKind::Hall, "HALL"),
        ("row", Some("hall"), HierarchyKind::Row, "GROUP_9"),
        ("group", Some("row"), HierarchyKind::DragonflyGroup, "ROW_0"),
        ("vertex", Some("row"), HierarchyKind::HypercubeNode, "ROW_1"),
        ("outer", Some("row"), HierarchyKind::TorusGroup, "ROW_2"),
        ("node", Some("outer"), HierarchyKind::TorusNode, "ROW_3"),
    ]
}

fn specs() -> Vec<HierarchyNodeSpec> {
    let rows = rows();
    let mut sibling = std::collections::BTreeMap::<Option<&str>, u32>::new();
    rows.iter()
        .enumerate()
        .map(|(traversal, (name, parent, kind, label))| {
            let order = sibling.entry(*parent).or_default();
            let spec = HierarchyNodeSpec::new(
                id(name),
                parent.map(id),
                *kind,
                *order,
                traversal as u32,
                *label,
            );
            *order += 1;
            spec
        })
        .collect()
}

fn build() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let metadata = TopologyMetadata {
        name: "topology-scope-kinds".into(),
        num_vertices: 0,
        estimated_edges: 0,
    };
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(dir.path(), metadata, 0).unwrap();
    builder
        .set_typed_identity(specs(), ReachabilityScopeContract::Global)
        .unwrap();
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    dir
}

fn index_of(name: &str) -> usize {
    rows().iter().position(|(n, ..)| *n == name).unwrap()
}

fn set_kind_byte(dir: &std::path::Path, name: &str, kind: u8) {
    let path = dir.join("identity/hierarchy.bin");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[index_of(name) * ROW_BYTES + KIND_OFFSET] = kind;
    std::fs::write(path, bytes).unwrap();
}

/// A consistent persisted kind change: give hierarchy node `node` the
/// built-in kind `kind`, rewriting the hierarchy kind bytes and the canonical
/// first-use `identity/kinds.json` table together (RT-ARCH-779).
fn set_kind_name(dir: &std::path::Path, node: &str, kind: HierarchyKind) {
    let registry_path = dir.join("identity/kinds.json");
    let registry: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&registry_path).unwrap()).unwrap();
    let table: Vec<String> = registry["hierarchy_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_string())
        .collect();
    let path = dir.join("identity/hierarchy.bin");
    let mut bytes = std::fs::read(&path).unwrap();
    let rows = bytes.len() / ROW_BYTES;
    let mut names: Vec<String> = (0..rows)
        .map(|row| table[bytes[row * ROW_BYTES + KIND_OFFSET] as usize].clone())
        .collect();
    names[index_of(node)] = kind.name().to_string();
    let mut first_use: Vec<String> = Vec::new();
    for (row, name) in names.iter().enumerate() {
        let index = match first_use.iter().position(|known| known == name) {
            Some(index) => index,
            None => {
                first_use.push(name.clone());
                first_use.len() - 1
            }
        };
        bytes[row * ROW_BYTES + KIND_OFFSET] = index as u8;
    }
    std::fs::write(path, bytes).unwrap();
    let entries: Vec<String> = first_use
        .iter()
        .map(|name| {
            let flags = HierarchyKind::from_name(name).unwrap().capabilities();
            let flags: Vec<&str> = [
                ("forwarding_owner", flags.forwarding_owner),
                ("owns_ports", flags.owns_ports),
            ]
            .into_iter()
            .filter_map(|(flag, set)| set.then_some(flag))
            .collect();
            format!(
                r#"{{"name":"{name}","flags":{}}}"#,
                serde_json::to_string(&flags).unwrap()
            )
        })
        .collect();
    let vertex_kinds = serde_json::to_string(&registry["vertex_kinds"]).unwrap();
    std::fs::write(
        registry_path,
        format!(
            r#"{{"schema":"computwin.graphir.kinds.v1","vertex_kinds":{vertex_kinds},"hierarchy_kinds":[{}]}}"#,
            entries.join(",")
        ),
    )
    .unwrap();
}

fn assert_both_axes(graph: &FabricGraph) {
    for (name, parent, kind, label) in rows() {
        let node = graph.hierarchy_node(id(name)).unwrap().unwrap();
        assert_eq!(node.kind(), kind, "{name}");
        assert_eq!(node.label(), label, "{name}");
        assert_eq!(node.parent().map(|p| p.id()), parent.map(id), "{name}");
        assert_eq!(
            kind.is_topology_scope(),
            !matches!(kind, HierarchyKind::Hall | HierarchyKind::Row)
        );
    }
    // Physical axis: every scope's physical Row is the one typed Row.
    for scope in ["group", "vertex", "outer", "node"] {
        let node = graph.hierarchy_node(id(scope)).unwrap().unwrap();
        assert_eq!(
            node.ancestor_of_kind(HierarchyKind::Row).unwrap().id(),
            id("row")
        );
    }
    // Logical axis: role-keyed nested ownership is preserved.
    let node = graph.hierarchy_node(id("node")).unwrap().unwrap();
    assert_eq!(
        node.ancestor_of_kind(HierarchyKind::TorusGroup)
            .unwrap()
            .id(),
        id("outer")
    );
    assert!(node
        .ancestor_of_kind(HierarchyKind::DragonflyGroup)
        .is_none());
}

#[test]
fn source_free_reopen_preserves_physical_row_and_role_keyed_scope_kinds() {
    let dir = build();
    let graph = FabricGraph::open(dir.path()).unwrap();
    assert_both_axes(&graph);
    let bytes = std::fs::read(dir.path().join("identity/hierarchy.bin")).unwrap();
    let kinds: Vec<u8> = (0..rows().len())
        .map(|i| bytes[i * ROW_BYTES + KIND_OFFSET])
        .collect();
    // Kind bytes index the graph's first-use kind table (RT-ARCH-779).
    assert_eq!(kinds, [0, 1, 2, 3, 4, 5]);
    let registry: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("identity/kinds.json")).unwrap())
            .unwrap();
    let names: Vec<&str> = registry["hierarchy_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "hall",
            "row",
            "dragonfly_group",
            "hypercube_node",
            "torus_group",
            "torus_node"
        ]
    );
}

#[test]
fn corrupt_scope_kind_bytes_fail_closed() {
    // A byte beyond the graph's six-entry kind table is a format error.
    for unknown in [6u8, u8::MAX] {
        let dir = build();
        set_kind_byte(dir.path(), "group", unknown);
        let message = FabricGraph::open(dir.path())
            .err()
            .expect("unknown kind")
            .to_string();
        assert!(
            message.contains(&format!(
                "hierarchy node 2 kind index {unknown} is outside identity/kinds.json (6 entries)"
            )),
            "{message}"
        );
    }
    // A raw byte rewrite that re-encodes a scope as another kind without its
    // table breaks the first-use table and is rejected (RT-ARCH-779).
    for (node, index) in [("group", 1u8), ("outer", 2u8)] {
        let dir = build();
        set_kind_byte(dir.path(), node, index);
        let message = FabricGraph::open(dir.path())
            .err()
            .expect("inconsistent kind table")
            .to_string();
        assert!(message.contains("breaks the first-use order"), "{message}");
    }
    // Re-encoding a scope as the physical Row kind (the old overload) leaves
    // no Dragonfly group owner: group-dependent queries cannot be answered.
    let dir = build();
    set_kind_name(dir.path(), "group", HierarchyKind::Row);
    let graph = FabricGraph::open(dir.path()).unwrap();
    let group = graph.hierarchy_node(id("group")).unwrap().unwrap();
    assert_eq!(group.kind(), HierarchyKind::Row);
    assert!(graph
        .hierarchy_nodes()
        .unwrap()
        .all(|n| n.kind() != HierarchyKind::DragonflyGroup));
    // Swapping two scope roles is visible to the role-keyed query.
    let dir = build();
    set_kind_name(dir.path(), "outer", HierarchyKind::DragonflyGroup);
    let graph = FabricGraph::open(dir.path()).unwrap();
    let node = graph.hierarchy_node(id("node")).unwrap().unwrap();
    assert!(node.ancestor_of_kind(HierarchyKind::TorusGroup).is_none());
    assert_eq!(
        node.ancestor_of_kind(HierarchyKind::DragonflyGroup)
            .unwrap()
            .id(),
        id("outer")
    );
}
