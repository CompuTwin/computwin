use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fs::OpenOptions;
use std::hint::black_box;
use std::io::{Seek, SeekFrom, Write};

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, GraphError, HierarchyKind,
    HierarchyNodeId, HierarchyNodeSpec, NodeType, PhysicalIdentityKind, ReachabilityDomain,
    ReachabilityScopeContract, TopologyMetadata, VertexAttrs, VertexId,
};
use tempfile::TempDir;

struct ThreadCountingAllocator;

thread_local! {
    static TRACK_ALLOCATIONS: Cell<bool> = const { Cell::new(false) };
    static ALLOCATION_COUNT: Cell<usize> = const { Cell::new(0) };
}

fn record_test_thread_allocation() {
    TRACK_ALLOCATIONS.with(|tracking| {
        if tracking.get() {
            ALLOCATION_COUNT.with(|count| count.set(count.get().saturating_add(1)));
        }
    });
}

unsafe impl GlobalAlloc for ThreadCountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_test_thread_allocation();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_test_thread_allocation();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_test_thread_allocation();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static TEST_ALLOCATOR: ThreadCountingAllocator = ThreadCountingAllocator;

fn allocations_during<T>(operation: impl FnOnce() -> T) -> (T, usize) {
    TRACK_ALLOCATIONS.with(|tracking| tracking.set(false));
    ALLOCATION_COUNT.with(|count| count.set(0));
    TRACK_ALLOCATIONS.with(|tracking| tracking.set(true));
    let value = operation();
    TRACK_ALLOCATIONS.with(|tracking| tracking.set(false));
    let allocations = ALLOCATION_COUNT.with(Cell::get);
    (value, allocations)
}

#[test]
fn stable_hierarchy_node_id_has_a_cross_toolchain_vector() {
    assert_eq!(
        HierarchyNodeId::from_stable_name("opaque/example").raw(),
        0x313c_3be1_e662_5c25,
        "persisted hierarchy identity must not depend on Rust's DefaultHasher implementation",
    );
}

fn metadata(vertices: u64) -> TopologyMetadata {
    TopologyMetadata {
        name: "typed-identity-test".into(),
        num_vertices: vertices,
        estimated_edges: 0,
    }
}

fn hierarchy() -> Vec<HierarchyNodeSpec> {
    let root = HierarchyNodeId::from_stable_name("root-id");
    let misleading_hall = HierarchyNodeId::from_stable_name("hall-id");
    let first_device = HierarchyNodeId::from_stable_name("first-device-id");
    let second_device = HierarchyNodeId::from_stable_name("second-device-id");
    vec![
        HierarchyNodeSpec::new(
            root,
            None,
            HierarchyKind::Datacenter,
            0,
            0,
            "arbitrary-root",
        ),
        HierarchyNodeSpec::new(
            misleading_hall,
            Some(root),
            HierarchyKind::Hall,
            0,
            1,
            "PLANE_0",
        ),
        HierarchyNodeSpec::new(
            first_device,
            Some(misleading_hall),
            HierarchyKind::Compute,
            0,
            2,
            "device.with.misleading.segments",
        ),
        HierarchyNodeSpec::new(
            second_device,
            Some(misleading_hall),
            HierarchyKind::Compute,
            1,
            3,
            "HALL_7",
        ),
    ]
}

fn build_typed_graph(scope: ReachabilityScopeContract) -> (TempDir, VertexId, VertexId) {
    let dir = TempDir::new().unwrap();
    let first = VertexId::from_path("opaque-port-label::uplink-west");
    let second = VertexId::from_path("another opaque port");
    let first_device = HierarchyNodeId::from_stable_name("first-device-id");
    let second_device = HierarchyNodeId::from_stable_name("second-device-id");

    let mut builder = GraphBuilder::new(dir.path(), metadata(2)).unwrap();
    builder.set_typed_identity(hierarchy(), scope).unwrap();
    builder
        .add_vertex(
            first,
            VertexAttrs::new(NodeType::ComputeNic, "opaque-port-label::uplink-west")
                .with_parent_id(first_device),
        )
        .unwrap();
    builder
        .add_vertex(
            second,
            VertexAttrs::new(NodeType::ComputeNic, "another opaque port")
                .with_parent_id(second_device),
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(first, second, 0),
            first,
            second,
            EdgeAttrs::new("typed-test-domain", 0, 100).with_segment_cable_names([
                "opaque-segment-z".to_string(),
                "opaque-segment-a".to_string(),
            ]),
        )
        .unwrap();
    let metadata = builder.finish().unwrap();
    assert_eq!(metadata.version, fabric_graph::CURRENT_GRAPH_FORMAT_VERSION);
    assert_eq!(metadata.id_derivation_version, 1);
    assert_eq!(metadata.physical_id_derivation_version, 1);
    (dir, first, second)
}

#[test]
fn borrowed_edge_attrs_reuse_validated_registry_without_allocating() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let graph = FabricGraph::open(dir.path()).expect("open current GraphIR");
    let edge = graph.edge(0).expect("one physical edge");

    let (attrs, allocations) = allocations_during(|| black_box(edge.attrs_ref().unwrap()));
    let (_, owned_allocations) = allocations_during(|| black_box(edge.attrs()));

    assert_eq!(
        allocations, 0,
        "borrowed edge evidence must remain zero-copy"
    );
    assert!(
        owned_allocations > 0,
        "allocation counter must observe owned String/Vec reconstruction"
    );
    assert_eq!(
        attrs.cable_id,
        fabric_graph::CableId::from_name("typed-test-domain")
    );
    assert_eq!(attrs.cable_name, Some("typed-test-domain"));
    assert_eq!(attrs.segment_cable_names.len(), 2);
    assert_eq!(attrs.segment_cable_names[0], "opaque-segment-z");
    assert_eq!(attrs.segment_cable_names[1], "opaque-segment-a");
    assert_eq!(attrs.strand_index, 0);
    assert_eq!(attrs.length_nm, Some(100));
    assert_eq!(attrs.status, fabric_graph::StrandStatus::Active);
    assert_eq!(attrs.wavelength_nm, None);
}

fn build_parallel_csr_graph() -> TempDir {
    let dir = TempDir::new().unwrap();
    let first = VertexId::from_path("csr-first");
    let second = VertexId::from_path("csr-second");
    let first_device = HierarchyNodeId::from_stable_name("first-device-id");
    let second_device = HierarchyNodeId::from_stable_name("second-device-id");
    let mut builder = GraphBuilder::new(dir.path(), metadata(2)).unwrap();
    builder
        .set_typed_identity(hierarchy(), ReachabilityScopeContract::Global)
        .unwrap();
    builder
        .add_vertex(
            first,
            VertexAttrs::new(NodeType::ComputeNic, "csr-first").with_parent_id(first_device),
        )
        .unwrap();
    builder
        .add_vertex(
            second,
            VertexAttrs::new(NodeType::ComputeNic, "csr-second").with_parent_id(second_device),
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    for ordinal in 0..2 {
        builder
            .add_edge(
                EdgeId::from_vertices(first, second, ordinal),
                first,
                second,
                EdgeAttrs::new(format!("csr-cable-{ordinal}"), ordinal, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    dir
}

#[test]
fn typed_hierarchy_parent_order_containment_and_scope_round_trip() {
    let (dir, first, second) = build_typed_graph(ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(vec![first_id(), second_id()]),
    ]));

    let graph = FabricGraph::open(dir.path()).unwrap();
    let first_vertex = graph.vertex_by_id(first).unwrap();
    let owner = first_vertex.parent_device().unwrap();
    assert_eq!(
        owner.id(),
        HierarchyNodeId::from_stable_name("first-device-id")
    );
    assert_eq!(owner.label(), "device.with.misleading.segments");
    assert_eq!(owner.sibling_order(), 0);
    assert_eq!(owner.traversal_order(), 2);

    let hall = owner.ancestor_of_kind(HierarchyKind::Hall).unwrap();
    assert_eq!(hall.label(), "PLANE_0");
    assert_eq!(hall.kind(), HierarchyKind::Hall);
    assert_eq!(hall.sibling_order(), 0);

    let owned: Vec<_> = owner.owned_vertices().map(|vertex| vertex.id()).collect();
    assert_eq!(owned, vec![first]);

    let scope = graph.reachability_scope().unwrap();
    assert!(!scope.is_global());
    assert_eq!(scope.domain_count(), 1);
    assert_eq!(scope.domain(0).unwrap(), &[0, 1]);
    assert_eq!(scope.domain_of(first_vertex.index()), Some(0));
    assert_eq!(
        scope.domain_of(graph.vertex_by_id(second).unwrap().index()),
        Some(0)
    );
}

#[test]
fn companion_membership_requires_the_exact_partition() {
    use fabric_graph::DomainMembershipComparison;

    let first = "opaque-port-label::uplink-west";
    let second = "another opaque port";
    let (directory, _, _) = build_typed_graph(ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(vec![first_id(), second_id()]),
    ]));
    let graph = FabricGraph::open(directory.path()).unwrap();
    let mut comparison = DomainMembershipComparison::new(&graph).unwrap();
    assert!(!comparison.complete());
    assert!(!comparison.match_domain([first]));
    assert!(!comparison.match_domain([first, first]));
    assert!(!comparison.match_domain([first, "absent"]));
    assert!(comparison.match_domain([second, first]));
    assert!(!comparison.match_domain([first, second]));
    assert!(comparison.complete());

    let (directory, _, _) = build_typed_graph(ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(vec![first_id()]),
        ReachabilityDomain::new(vec![second_id()]),
    ]));
    let graph = FabricGraph::open(directory.path()).unwrap();
    let mut comparison = DomainMembershipComparison::new(&graph).unwrap();
    assert!(!comparison.match_domain([first, second]));
    assert!(comparison.match_domain([second]));
    assert!(!comparison.complete());
    assert!(comparison.match_domain([first]));
    assert!(comparison.complete());
}

fn first_id() -> VertexId {
    VertexId::from_path("opaque-port-label::uplink-west")
}

fn second_id() -> VertexId {
    VertexId::from_path("another opaque port")
}

#[test]
fn current_writer_refuses_to_emit_without_typed_identity() {
    let dir = TempDir::new().unwrap();
    let vertex = VertexId::from_path("unowned");
    let mut builder = GraphBuilder::new(dir.path(), metadata(1)).unwrap();
    builder
        .add_vertex(vertex, VertexAttrs::new(NodeType::ComputeNic, "unowned"))
        .unwrap();
    let error = builder.vertices_complete().unwrap_err();
    assert!(matches!(
        error,
        GraphError::MissingEvidence {
            format_version: fabric_graph::CURRENT_GRAPH_FORMAT_VERSION,
            ..
        }
    ));
    assert!(!dir.path().join("meta.json").exists());
}

#[test]
fn current_reader_rejects_missing_physical_derivation_metadata() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let metadata_path = dir.path().join("meta.json");
    let mut persisted: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&metadata_path).unwrap()).unwrap();
    persisted
        .as_object_mut()
        .unwrap()
        .remove("physical_id_derivation_version");
    std::fs::write(
        &metadata_path,
        serde_json::to_vec_pretty(&persisted).unwrap(),
    )
    .unwrap();

    // The meta.json requires every field (RT-ARCH-763): the strict
    // decode rejects the graph and names the missing key.
    let error = open_error(dir.path());
    assert!(
        error
            .to_string()
            .contains("missing field `physical_id_derivation_version`"),
        "{error}"
    );
}

#[test]
fn builder_rejects_missing_parent_and_incomplete_scope() {
    let dir = TempDir::new().unwrap();
    let first = first_id();
    let second = second_id();
    let mut builder = GraphBuilder::new(dir.path(), metadata(2)).unwrap();
    builder
        .set_typed_identity(
            hierarchy(),
            ReachabilityScopeContract::Domains(vec![ReachabilityDomain::new(vec![first])]),
        )
        .unwrap();

    let error = builder
        .add_vertex(
            first,
            VertexAttrs::new(NodeType::ComputeNic, "opaque-port-label::uplink-west"),
        )
        .unwrap_err();
    assert!(error.to_string().contains("explicit parent device"));

    builder
        .add_vertex(
            first,
            VertexAttrs::new(NodeType::ComputeNic, "opaque-port-label::uplink-west")
                .with_parent_id(HierarchyNodeId::from_stable_name("first-device-id")),
        )
        .unwrap();
    builder
        .add_vertex(
            second,
            VertexAttrs::new(NodeType::ComputeNic, "another opaque port")
                .with_parent_id(HierarchyNodeId::from_stable_name("second-device-id")),
        )
        .unwrap();
    let error = builder.vertices_complete().unwrap_err();
    assert!(error.to_string().contains("has no reachability domain"));
}

#[test]
fn builder_rejects_noncanonical_sibling_traversal_order() {
    let dir = TempDir::new().unwrap();
    let mut noncanonical = hierarchy();
    noncanonical[2].traversal_order = 3;
    noncanonical[3].traversal_order = 2;
    let mut builder = GraphBuilder::new(dir.path(), metadata(0)).unwrap();

    let error = builder
        .set_typed_identity(noncanonical, ReachabilityScopeContract::Global)
        .unwrap_err();
    assert!(
        error.to_string().contains("canonical pre-order"),
        "unexpected error: {error}"
    );
}

fn overwrite_u32(path: &std::path::Path, offset: u64, value: u32) {
    let mut file = OpenOptions::new().write(true).open(path).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(&value.to_le_bytes()).unwrap();
}

fn overwrite_u64(path: &std::path::Path, offset: u64, value: u64) {
    let mut file = OpenOptions::new().write(true).open(path).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(&value.to_le_bytes()).unwrap();
}

fn overwrite_u8(path: &std::path::Path, offset: u64, value: u8) {
    let mut file = OpenOptions::new().write(true).open(path).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(&[value]).unwrap();
}

fn open_error(dir: &std::path::Path) -> GraphError {
    match FabricGraph::open(dir) {
        Ok(_) => panic!("corrupt graph must fail to open"),
        Err(error) => error,
    }
}

/// RT-ARCH-775: open re-derives every vertex ID from its persisted path, so
/// swapped path rows cannot make `vertex_by_path` resolve to the other row.
#[test]
fn open_rejects_vertex_path_not_derived_from_its_stable_id() {
    let dir = build_parallel_csr_graph();
    let paths = dir.path().join("vertices/paths.txt");
    assert_eq!(
        std::fs::read_to_string(&paths).unwrap(),
        "csr-first\ncsr-second\n"
    );
    std::fs::write(&paths, "csr-second\ncsr-first\n").unwrap();
    match open_error(dir.path()) {
        GraphError::PhysicalIdentityMismatch {
            kind,
            name,
            expected,
            actual,
        } => {
            assert_eq!(kind, PhysicalIdentityKind::Vertex);
            assert!(name == "csr-first" || name == "csr-second", "{name}");
            assert_eq!(expected, VertexId::from_path(&name).raw());
            assert_ne!(actual, expected);
        }
        other => panic!("expected a vertex identity mismatch, got {other}"),
    }
}

#[test]
fn open_rejects_in_range_csr_neighbor_that_contradicts_edge_endpoints() {
    let dir = build_parallel_csr_graph();
    overwrite_u32(&dir.path().join("topology/forward.neighbors"), 0, 0);
    let error = open_error(dir.path());
    assert!(
        error.to_string().contains("contradicts edge"),
        "unexpected error: {error}"
    );
}

#[test]
fn open_rejects_in_range_csr_edge_index_rewrite() {
    let dir = build_parallel_csr_graph();
    overwrite_u32(&dir.path().join("topology/forward.edge_idx"), 0, 1);
    let error = open_error(dir.path());
    assert!(
        error.to_string().contains("twice under endpoint"),
        "unexpected error: {error}"
    );
}

/// RT-ARCH-775: every edge has exactly one forward CSR row under each of its
/// endpoints. Edge 0 listed twice under vertex 0 and never under vertex 1
/// still totals two rows per edge, so a count-only check accepted it.
#[test]
fn open_rejects_csr_edge_listed_twice_under_one_endpoint() {
    let dir = build_parallel_csr_graph();
    let topology = dir.path().join("topology");
    for (index, offset) in [0u64, 3, 4].into_iter().enumerate() {
        overwrite_u64(&topology.join("forward.offsets"), 8 * index as u64, offset);
    }
    for (index, neighbor) in [1u32, 1, 1, 0].into_iter().enumerate() {
        overwrite_u32(
            &topology.join("forward.neighbors"),
            4 * index as u64,
            neighbor,
        );
    }
    for (index, edge) in [0u32, 1, 0, 1].into_iter().enumerate() {
        overwrite_u32(&topology.join("forward.edge_idx"), 4 * index as u64, edge);
    }
    let error = open_error(dir.path());
    assert!(
        matches!(error, GraphError::InvalidFormat(_))
            && error.to_string().contains("CSR edge index 0")
            && error.to_string().contains("twice under endpoint"),
        "unexpected error: {error}"
    );
}

/// RT-ARCH-775 guard: a self-loop has both of its rows under its one vertex.
#[test]
fn open_accepts_csr_self_loop_listed_twice_under_its_vertex() {
    let dir = TempDir::new().unwrap();
    let first = VertexId::from_path("csr-first");
    let second = VertexId::from_path("csr-second");
    let mut builder = GraphBuilder::new(dir.path(), metadata(2)).unwrap();
    builder
        .set_typed_identity(hierarchy(), ReachabilityScopeContract::Global)
        .unwrap();
    for (id, path, device) in [
        (first, "csr-first", "first-device-id"),
        (second, "csr-second", "second-device-id"),
    ] {
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::ComputeNic, path)
                    .with_parent_id(HierarchyNodeId::from_stable_name(device)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (ordinal, (a, b)) in [(first, first), (first, second)].into_iter().enumerate() {
        builder
            .add_edge(
                EdgeId::from_vertices(a, b, 0),
                a,
                b,
                EdgeAttrs::new(format!("csr-cable-{ordinal}"), 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap_or_else(|error| panic!("{error}"));
    let row = graph.vertex_by_path("csr-first").unwrap();
    assert_eq!(graph.degree(row.index()), 3);
}

#[test]
fn open_rejects_csr_final_offset_mismatch_without_panicking() {
    let dir = build_parallel_csr_graph();
    overwrite_u64(&dir.path().join("topology/forward.offsets"), 16, 3);
    let error = open_error(dir.path());
    assert!(
        error.to_string().contains("final offset"),
        "unexpected error: {error}"
    );
}

#[test]
fn open_rejects_nonmonotone_csr_offsets_without_panicking() {
    let dir = build_parallel_csr_graph();
    overwrite_u64(&dir.path().join("topology/forward.offsets"), 8, 4);
    overwrite_u64(&dir.path().join("topology/forward.offsets"), 16, 3);
    let error = open_error(dir.path());
    assert!(
        error.to_string().contains("not monotone"),
        "unexpected error: {error}"
    );
}

#[test]
fn open_preserves_fail_closed_empty_optional_index_directory_semantics() {
    let dir = build_parallel_csr_graph();
    std::fs::create_dir(dir.path().join("physical")).unwrap();
    let error = open_error(dir.path());
    assert!(
        error.to_string().contains("physical/meta.json")
            || error.to_string().contains("snapshot does not contain"),
        "unexpected error: {error}"
    );
}

#[test]
fn open_rejects_dangling_vertex_parent() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    overwrite_u32(
        &dir.path().join("identity/vertex_parents.bin"),
        0,
        u32::MAX - 1,
    );
    let error = open_error(dir.path());
    assert!(error.to_string().contains("vertex parent reference"));
}

#[test]
fn open_rejects_cyclic_hierarchy_parent() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    // Make the hall (row 1) a child of its compute child (row 2).
    // Packed rows are 24 bytes; parent follows the first 8-byte stable ID.
    overwrite_u32(&dir.path().join("identity/hierarchy.bin"), 32, 2);
    let error = open_error(dir.path());
    assert!(
        error.to_string().contains("hierarchy parent cycle"),
        "unexpected error: {error}"
    );
}

#[test]
fn open_rejects_noncanonical_sibling_traversal_order() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    // Preserve a complete unique 0-based traversal sequence while reversing
    // the two compute siblings relative to their explicit sibling order.
    overwrite_u32(&dir.path().join("identity/hierarchy.bin"), 68, 3);
    overwrite_u32(&dir.path().join("identity/hierarchy.bin"), 92, 2);
    let error = open_error(dir.path());
    assert!(
        error.to_string().contains("canonical pre-order"),
        "unexpected error: {error}"
    );
}

#[test]
fn open_rejects_unknown_reachability_member() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    overwrite_u32(
        &dir.path().join("identity/reachability_members.bin"),
        0,
        u32::MAX - 1,
    );
    let error = open_error(dir.path());
    assert!(error.to_string().contains("reachability domain member"));
}

#[test]
fn open_rejects_identity_table_cardinality_mismatch() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let path = dir.path().join("identity/vertex_parents.bin");
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(4)
        .unwrap();
    let error = open_error(dir.path());
    assert!(error
        .to_string()
        .contains("vertex parent table cardinality"));
}

#[test]
fn exact_segment_ids_remain_distinct_and_resolve_to_one_edge_cut() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let graph = FabricGraph::open(dir.path()).unwrap();
    let left = fabric_graph::CableId::from_name("opaque-segment-z");
    let right = fabric_graph::CableId::from_name("opaque-segment-a");
    assert_ne!(left, right);
    let left_cut = graph.fail_cable(left).unwrap();
    let right_cut = graph.fail_cable(right).unwrap();
    assert!(!left_cut.edges.is_empty());
    assert_eq!(left_cut.edges, right_cut.edges);
    let public_ids = graph.cable_ids();
    assert_eq!(public_ids.len(), 2);
    assert!(public_ids.contains(&left));
    assert!(public_ids.contains(&right));
    assert!(!public_ids.contains(&fabric_graph::CableId::from_name("typed-test-domain")));
    assert_eq!(graph.cable_id_by_name("opaque-segment-z").unwrap(), left);
    assert!(graph.cable_id_by_name("opaque-segment-missing").is_err());
    assert!(graph
        .fail_cable(fabric_graph::CableId::from_name("typed-test-domain"))
        .is_err());
}

/// Two lane routes share one breakout patch; each keeps a private trunk.
fn build_shared_segment_graph() -> (TempDir, VertexId, VertexId) {
    let dir = TempDir::new().unwrap();
    let first = VertexId::from_path("opaque-port-label::uplink-west");
    let second = VertexId::from_path("another opaque port");
    let mut builder = GraphBuilder::new(dir.path(), metadata(2)).unwrap();
    builder
        .set_typed_identity(hierarchy(), ReachabilityScopeContract::Global)
        .unwrap();
    for (vertex, path, owner) in [
        (first, "opaque-port-label::uplink-west", "first-device-id"),
        (second, "another opaque port", "second-device-id"),
    ] {
        builder
            .add_vertex(
                vertex,
                VertexAttrs::new(NodeType::ComputeNic, path)
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (strand, domain, trunk) in [
        (0, "lane-0-route", "trunk-0"),
        (1, "lane-1-route", "trunk-1"),
    ] {
        builder
            .add_edge(
                EdgeId::from_vertices(first, second, strand),
                first,
                second,
                EdgeAttrs::new(domain, strand, 100)
                    .with_segment_cable_names(["shared-patch".to_string(), trunk.to_string()]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (dir, first, second)
}

#[test]
fn shared_segment_cut_fails_every_route_and_private_segment_only_its_own() {
    let (dir, _, _) = build_shared_segment_graph();
    let graph = FabricGraph::open(dir.path()).unwrap();
    let shared = graph.fail_cable_by_name("shared-patch").unwrap();
    let lane0 = graph.fail_cable_by_name("trunk-0").unwrap();
    let lane1 = graph.fail_cable_by_name("trunk-1").unwrap();
    assert_eq!(shared.edges.len(), 2);
    assert_eq!(lane0.edges.len(), 1);
    assert_eq!(lane1.edges.len(), 1);
    assert!(lane0.edges.is_disjoint(&lane1.edges));
    assert_eq!(&lane0.edges | &lane1.edges, shared.edges);
    let mut public = graph.cable_ids();
    public.sort_unstable();
    let mut expected = ["shared-patch", "trunk-0", "trunk-1"].map(fabric_graph::CableId::from_name);
    expected.sort_unstable();
    assert_eq!(public, expected);
}

#[test]
fn redeclared_failure_domain_with_different_segments_fails_closed() {
    let dir = TempDir::new().unwrap();
    let first = VertexId::from_path("opaque-port-label::uplink-west");
    let second = VertexId::from_path("another opaque port");
    let mut builder = GraphBuilder::new(dir.path(), metadata(2)).unwrap();
    builder
        .set_typed_identity(hierarchy(), ReachabilityScopeContract::Global)
        .unwrap();
    for (vertex, path, owner) in [
        (first, "opaque-port-label::uplink-west", "first-device-id"),
        (second, "another opaque port", "second-device-id"),
    ] {
        builder
            .add_vertex(
                vertex,
                VertexAttrs::new(NodeType::ComputeNic, path)
                    .with_parent_id(HierarchyNodeId::from_stable_name(owner)),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(first, second, 0),
            first,
            second,
            EdgeAttrs::new("route", 0, 100)
                .with_segment_cable_names(["patch".to_string(), "trunk-0".to_string()]),
        )
        .unwrap();
    let error = builder
        .add_edge(
            EdgeId::from_vertices(first, second, 1),
            first,
            second,
            EdgeAttrs::new("route", 1, 100)
                .with_segment_cable_names(["patch".to_string(), "trunk-1".to_string()]),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        GraphError::ContradictoryPhysicalDeclaration { ref details, .. }
            if details.contains("segment membership changed")
    ));
}

#[test]
fn open_rejects_corrupt_edge_status_and_foreign_failure_domain() {
    let (status_dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    // PackedEdgeAttrs.status is byte 24 in the 32-byte row (GraphIR 13).
    overwrite_u8(&status_dir.path().join("edges/cable_attrs.bin"), 24, 0xff);
    let error = open_error(status_dir.path());
    assert!(error.to_string().contains("unknown strand status"));

    // Membership rows are (domain ordinal, segment ordinal) u32 pairs; the last
    // segment ordinal can leave the registry while staying canonically ordered.
    let (domain_dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    overwrite_u32(
        &domain_dir.path().join("edges/cable_segment_members.bin"),
        12,
        0xdead_beef,
    );
    let error = open_error(domain_dir.path());
    assert!(error
        .to_string()
        .contains("does not name a registry domain and public segment"));

    // The logical domain row (ordinal 0) is not a public segment.
    let (internal_dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    overwrite_u32(
        &internal_dir.path().join("edges/cable_segment_members.bin"),
        4,
        0,
    );
    let error = open_error(internal_dir.path());
    assert!(error
        .to_string()
        .contains("does not name a registry domain and public segment"));

    let (order_dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let members = order_dir.path().join("edges/cable_segment_members.bin");
    let pairs = std::fs::read(&members).unwrap();
    assert_eq!(pairs.len(), 16);
    std::fs::write(&members, [&pairs[8..], &pairs[..8]].concat()).unwrap();
    let error = open_error(order_dir.path());
    assert!(error.to_string().contains("not strictly ascending"));

    let (orphan_dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let members = orphan_dir.path().join("edges/cable_segment_members.bin");
    let pairs = std::fs::read(&members).unwrap();
    std::fs::write(&members, &pairs[..8]).unwrap();
    let error = open_error(orphan_dir.path());
    assert!(error.to_string().contains("belongs to no failure domain"));

    let (public_dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    overwrite_u8(
        &public_dir.path().join("edges/cable_public_flags.bin"),
        0,
        2,
    );
    let error = open_error(public_dir.path());
    assert!(error.to_string().contains("invalid public-segment flag"));
}

#[test]
fn open_reports_cable_registry_collision_with_both_names() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let ids_path = dir.path().join("edges/cable_ids.bin");
    let first = u64::from_le_bytes(std::fs::read(&ids_path).unwrap()[0..8].try_into().unwrap());
    overwrite_u64(&ids_path, 8, first);
    let error = open_error(dir.path());
    assert!(matches!(
        error,
        GraphError::PhysicalIdentityCollision {
            ref existing_name,
            ref conflicting_name,
            ..
        } if existing_name == "typed-test-domain" && conflicting_name == "opaque-segment-z"
    ));
}

#[test]
fn passive_equipment_appends_hierarchy_tag_without_changing_old_tags_or_network_ownership() {
    let old = [
        HierarchyKind::Region,
        HierarchyKind::Campus,
        HierarchyKind::Datacenter,
        HierarchyKind::Floor,
        HierarchyKind::Hall,
        HierarchyKind::Plane,
        HierarchyKind::Row,
        HierarchyKind::Rack,
        HierarchyKind::Tray,
        HierarchyKind::Switch,
        HierarchyKind::Compute,
        HierarchyKind::PatchPanel,
        HierarchyKind::PanelFrame,
        HierarchyKind::Nic,
        HierarchyKind::Transceiver,
        HierarchyKind::Connector,
        HierarchyKind::Gpu,
        HierarchyKind::NvSwitch,
    ];
    for (tag, kind) in old.iter().enumerate() {
        assert_eq!(*kind as u8, tag as u8);
    }
    assert_eq!(HierarchyKind::RackEquipment as u8, 18);
    assert!(!HierarchyKind::RackEquipment.capabilities().owns_ports);
    let dir = TempDir::new().unwrap();
    let kinds: Vec<_> = old
        .into_iter()
        .chain([HierarchyKind::RackEquipment])
        .collect();
    let rows: Vec<_> = kinds
        .iter()
        .enumerate()
        .map(|(index, kind)| {
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(&format!("role-{index}")),
                None,
                *kind,
                index as u32,
                index as u32,
                format!("role-{index}"),
            )
        })
        .collect();
    let mut builder = GraphBuilder::new(dir.path(), metadata(0)).unwrap();
    builder
        .set_typed_identity(rows.clone(), ReachabilityScopeContract::Global)
        .unwrap();
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    assert_eq!(graph.num_vertices(), 0);
    for row in &rows {
        assert_eq!(
            row.kind,
            graph.hierarchy_node(row.id).unwrap().unwrap().kind()
        );
    }
    drop(graph);
    // Packed hierarchy rows retain their existing24-byte format and kind offset12.
    overwrite_u8(
        &dir.path().join("identity/hierarchy.bin"),
        18 * 24 + 12,
        255,
    );
    assert!(open_error(dir.path()).to_string().contains("kind"));
}

/// One test per versioned graph family: v1 is read and any other value is rejected with the
/// common message, before any strict decode of the rest of the artifact.
#[test]
fn the_graph_format_and_id_derivations_are_v1_and_any_other_is_rejected() {
    assert_eq!(fabric_graph::CURRENT_GRAPH_FORMAT_VERSION, 1);
    assert_eq!(fabric_graph::PHYSICAL_ID_DERIVATION_VERSION, 1);
    for (field, what) in [
        ("version", "graph"),
        ("id_derivation_version", "graph ID derivation"),
        ("physical_id_derivation_version", "physical ID derivation"),
    ] {
        let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
        let path = dir.path().join("meta.json");
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written[field], 1, "{field}");
        FabricGraph::open(dir.path()).expect("a v1 graph is read");
        for other in [0, 2, 15] {
            let mut meta = written.clone();
            meta[field] = other.into();
            std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
            let error = open_error(dir.path());
            assert!(
                matches!(&error, GraphError::InvalidFormat(message)
                    if *message == format!("unsupported {what} format: found {other}, accepted 1")),
                "{field} {other}: {error}"
            );
        }
    }
}

/// RT-ARCH-763: meta.json carries no tier count or tier ranges;
/// tier membership is derived per vertex.
#[test]
fn current_meta_json_has_no_tier_fields() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("meta.json")).unwrap()).unwrap();
    assert_eq!(meta["version"], 1);
    let object = meta.as_object().unwrap();
    assert!(!object.contains_key("tiers"), "{meta}");
    assert!(!object.contains_key("tier_ranges"), "{meta}");
}

/// Raw little-endian u64 rows of a GraphIR table.
fn u64_rows(path: &std::path::Path) -> Vec<u64> {
    std::fs::read(path)
        .unwrap()
        .chunks_exact(8)
        .map(|row| u64::from_le_bytes(row.try_into().unwrap()))
        .collect()
}

#[test]
fn current_writer_omits_id_maps_and_reverse_csr() {
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    assert!(!dir.path().join("indexes").exists());
    for suffix in ["offsets", "neighbors", "edge_idx"] {
        assert!(
            !dir.path()
                .join(format!("topology/reverse.{suffix}"))
                .exists(),
            "topology/reverse.{suffix}"
        );
    }
    let graph = FabricGraph::open(dir.path()).unwrap();
    let vertex_ids = u64_rows(&dir.path().join("vertices/ids.bin"));
    let edge_ids = u64_rows(&dir.path().join("edges/ids.bin"));
    assert!(!vertex_ids.is_empty() && !edge_ids.is_empty());
    for (row, &id) in vertex_ids.iter().enumerate() {
        assert_eq!(
            graph
                .vertex_by_id(VertexId::from_raw(id))
                .map(|vertex| vertex.index()),
            Some(row as u32)
        );
    }
    for (row, &id) in edge_ids.iter().enumerate() {
        assert_eq!(
            graph
                .edge_by_id(EdgeId::from_raw(id))
                .map(|edge| edge.index()),
            Some(row as u32)
        );
    }
}

/// Overwrite row 1 of a u64 ID table with row 0's ID.
fn repeat_first_id(path: &std::path::Path) {
    let mut bytes = std::fs::read(path).unwrap();
    let first: [u8; 8] = bytes[..8].try_into().unwrap();
    bytes[8..16].copy_from_slice(&first);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn duplicate_vertex_id_rows_are_rejected_naming_both_rows() {
    let dir = build_parallel_csr_graph();
    repeat_first_id(&dir.path().join("vertices/ids.bin"));
    let error = open_error(dir.path()).to_string();
    assert!(
        error.contains("duplicate stable vertex ID") && error.contains("at rows 0 and 1"),
        "{error}"
    );
}

#[test]
fn duplicate_edge_id_rows_are_rejected_naming_both_rows() {
    let dir = build_parallel_csr_graph();
    repeat_first_id(&dir.path().join("edges/ids.bin"));
    let error = open_error(dir.path()).to_string();
    assert!(
        error.contains("duplicate stable edge ID") && error.contains("at rows 0 and 1"),
        "{error}"
    );
}

fn graph_entries(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        out.push(path.strip_prefix(root).unwrap().to_path_buf());
        if path.is_dir() {
            graph_entries(root, &path, out);
        }
    }
}

#[test]
fn current_writer_entries_are_all_registered() {
    let (typed, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let parallel = build_parallel_csr_graph();
    for dir in [typed.path(), parallel.path()] {
        let mut entries = Vec::new();
        graph_entries(dir, dir, &mut entries);
        assert!(entries.len() > 20, "{entries:?}");
        for entry in entries {
            assert!(
                fabric_graph::is_graph_format_entry(&entry),
                "writer entry {} is not registered",
                entry.display()
            );
        }
    }
    for retired in [
        "indexes",
        "indexes/vertex_id_map.bin",
        "topology/reverse.offsets",
    ] {
        assert!(
            !fabric_graph::is_graph_format_entry(std::path::Path::new(retired)),
            "{retired}"
        );
    }
}

/// RT-ARCH-775: reserved bytes of a hierarchy row must be zero.
#[test]
fn open_rejects_nonzero_hierarchy_row_reserved_bytes() {
    for byte in 13..16u64 {
        let dir = build_parallel_csr_graph();
        overwrite_u8(&dir.path().join("identity/hierarchy.bin"), byte, 0xaa);
        let error = open_error(dir.path()).to_string();
        assert!(
            error.contains("hierarchy row 0") && error.contains("reserved"),
            "byte {byte}: {error}"
        );
    }
}

/// RT-ARCH-775: reserved bytes of the reachability header must be zero.
#[test]
fn open_rejects_nonzero_reachability_header_reserved_bytes() {
    for byte in 1..4u64 {
        let dir = build_parallel_csr_graph();
        overwrite_u8(
            &dir.path().join("identity/reachability_header.bin"),
            byte,
            0x11,
        );
        let error = open_error(dir.path()).to_string();
        assert!(
            error.contains("reachability header") && error.contains("reserved"),
            "byte {byte}: {error}"
        );
    }
}

/// RT-ARCH-775, RT-ARCH-779: a vertex kind row is one known kind byte per
/// vertex; an unknown byte or an extra row fails open.
#[test]
fn open_rejects_unknown_or_extra_vertex_kind_bytes() {
    let dir = build_parallel_csr_graph();
    overwrite_u8(&dir.path().join("vertices/kinds.bin"), 0, 0xff);
    let error = open_error(dir.path()).to_string();
    assert!(
        error.contains("vertex 0 kind index 255 is outside identity/kinds.json"),
        "{error}"
    );
    let dir = build_parallel_csr_graph();
    let path = dir.path().join("vertices/kinds.bin");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.push(bytes[0]);
    std::fs::write(&path, bytes).unwrap();
    let error = open_error(dir.path()).to_string();
    assert!(error.contains("cardinality"), "{error}");
}

/// RT-ARCH-779: one kind byte per vertex and a 24-byte attribute row only
/// for each PhysicalCable edge.
#[test]
fn current_writer_stores_kind_bytes_and_attributes_only_for_cable_edges() {
    let dir = TempDir::new().unwrap();
    let owner = HierarchyNodeId::from_stable_name("switch");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "sparse".into(),
            num_vertices: 3,
            estimated_edges: 3,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(owner, None, HierarchyKind::Switch, 0, 0, "switch")
                    .with_switch_tier(Some(fabric_graph::SwitchTierAssignment {
                        ordinal: 0,
                        role: fabric_graph::SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    })),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    let kinds = [
        ("a", NodeType::LeafPort),
        ("b", NodeType::LeafPort),
        ("hub", NodeType::CrossbarPort),
    ];
    for (path, kind) in kinds {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(kind, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    let hub = VertexId::from_path("hub");
    for (index, path) in ["a", "b"].iter().enumerate() {
        let port = VertexId::from_path(path);
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(port, hub, index as u16),
                port,
                hub,
                owner,
            )
            .unwrap();
    }
    let (a, b) = (VertexId::from_path("a"), VertexId::from_path("b"));
    builder
        .add_edge(
            EdgeId::from_vertices(a, b, 7),
            a,
            b,
            EdgeAttrs::new("sparse-cable", 7, 250),
        )
        .unwrap();
    builder.finish().unwrap();

    let file_len = |path: &str| {
        std::fs::metadata(dir.path().join(path))
            .map(|m| m.len())
            .ok()
    };
    assert_eq!(file_len("vertices/kinds.bin"), Some(3));
    assert_eq!(file_len("vertices/attrs.bin"), None);
    assert_eq!(file_len("edges/cable_attrs.bin"), Some(32));
    assert_eq!(file_len("edges/attrs.bin"), None);
    let relations = std::fs::read(dir.path().join("edges/relations.bin")).unwrap();
    assert_eq!(relations.len(), 3 * 16);
    for row in relations.chunks_exact(16) {
        assert_eq!(&row[8..12], &[0; 4], "relation ordinal");
    }

    let graph = FabricGraph::open(dir.path()).unwrap();
    for (path, kind) in kinds {
        assert_eq!(graph.vertex_by_path(path).unwrap().node_type(), kind);
    }
    let mut forwarding = 0;
    for edge in graph.edges() {
        match edge.attrs_ref() {
            Some(attrs) => {
                assert_eq!(attrs.length_nm, Some(250));
                assert_eq!(attrs.strand_index, 7);
                assert_eq!(attrs.status, fabric_graph::StrandStatus::Active);
            }
            None => forwarding += 1,
        }
    }
    assert_eq!(forwarding, 2);
}

/// A rack holding a GPU and an NvSwitch joined by `links` internal links
/// (`rack/link-<i>`), plus a compute host whose two ports share the physical
/// cable `cable-0`.
fn internal_link_graph(links: usize) -> TempDir {
    let dir = TempDir::new().unwrap();
    let rack = HierarchyNodeId::from_stable_name("rack");
    let gpu = HierarchyNodeId::from_stable_name("gpu");
    let asic = HierarchyNodeId::from_stable_name("asic");
    let host = HierarchyNodeId::from_stable_name("host");
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: "internal-links".into(),
            num_vertices: 2 * links as u64 + 2,
            estimated_edges: links as u64 + 1,
        },
        1,
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(rack, None, HierarchyKind::Rack, 0, 0, "rack"),
                HierarchyNodeSpec::new(gpu, Some(rack), HierarchyKind::Gpu, 0, 1, "gpu"),
                HierarchyNodeSpec::new(asic, Some(rack), HierarchyKind::NvSwitch, 1, 2, "asic"),
                HierarchyNodeSpec::new(host, Some(rack), HierarchyKind::Compute, 2, 3, "host"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    let mut vertices = Vec::new();
    for i in 0..links {
        vertices.push((format!("gpu/port{i}"), NodeType::GenericPort, gpu));
        vertices.push((format!("asic/port{i}"), NodeType::NvSwitchPort, asic));
    }
    vertices.push(("host/c0".into(), NodeType::GenericPort, host));
    vertices.push(("host/c1".into(), NodeType::GenericPort, host));
    for (path, kind, owner) in &vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(*kind, path.as_str()).with_parent_id(*owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for i in 0..links {
        builder
            .add_internal_link(
                VertexId::from_path(&format!("gpu/port{i}")),
                VertexId::from_path(&format!("asic/port{i}")),
                rack,
                &format!("rack/link-{i}"),
            )
            .unwrap();
    }
    let (a, b) = (
        VertexId::from_path("host/c0"),
        VertexId::from_path("host/c1"),
    );
    builder
        .add_edge(
            EdgeId::from_vertices(a, b, 0),
            a,
            b,
            EdgeAttrs::new("cable-0", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();
    dir
}

/// RT-ARCH-779: per-edge queries on an InternalLink edge borrow the persisted
/// relation; none of them clones the link identity.
#[test]
fn internal_link_edge_queries_do_not_allocate() {
    let dir = internal_link_graph(1);
    let graph = FabricGraph::open(dir.path()).unwrap();
    let edge = graph
        .edges()
        .find(|edge| edge.relation_kind() == fabric_graph::EdgeRelationKind::InternalLink)
        .unwrap();
    let (attrs, count) = allocations_during(|| black_box(edge.attrs_ref()).is_none());
    assert!(attrs);
    assert_eq!(count, 0, "attrs_ref allocated");
    let (cable, count) = allocations_during(|| black_box(edge.cable_id()).is_none());
    assert!(cable);
    assert_eq!(count, 0, "cable_id allocated");
    let (kind, count) = allocations_during(|| black_box(edge.relation_kind()));
    assert_eq!(kind, fabric_graph::EdgeRelationKind::InternalLink);
    assert_eq!(count, 0, "relation_kind allocated");
    let (same, count) =
        allocations_during(|| black_box(edge.internal_link_identity()) == Some("rack/link-0"));
    assert!(same);
    assert_eq!(count, 0, "internal_link_identity allocated");
}

/// RT-ARCH-779: cutting a cable touches only that cable's edges, so its cost
/// does not grow with unrelated internal links.
#[test]
fn fail_cable_cost_is_independent_of_unrelated_internal_links() {
    let mut counts = Vec::new();
    for links in [16, 256] {
        let dir = internal_link_graph(links);
        let graph = FabricGraph::open(dir.path()).unwrap();
        let (failure, count) = allocations_during(|| graph.fail_cable_by_name("cable-0"));
        let failure = failure.unwrap();
        let cable_edges = graph
            .edges()
            .filter(|edge| edge.cable_id().is_some())
            .map(|edge| edge.index())
            .collect::<Vec<_>>();
        assert_eq!(cable_edges.len(), 1);
        assert_eq!(failure.failed_edge_count(), 1);
        assert!(failure.is_edge_failed(cable_edges[0]));
        counts.push(count);
    }
    assert_eq!(
        counts[0], counts[1],
        "fail_cable cost grew with internal links"
    );
}

fn kinds_json(dir: &std::path::Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join("identity/kinds.json")).unwrap()).unwrap()
}

/// Write `value` back in the registry's canonical field order (serde_json's
/// `Value` sorts object keys).
fn write_kinds_json(dir: &std::path::Path, value: &serde_json::Value) {
    let axis = |key: &str| {
        value[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| format!(r#"{{"name":{},"flags":{}}}"#, entry["name"], entry["flags"]))
            .collect::<Vec<_>>()
            .join(",")
    };
    std::fs::write(
        dir.join("identity/kinds.json"),
        format!(
            r#"{{"schema":{},"vertex_kinds":[{}],"hierarchy_kinds":[{}]}}"#,
            value["schema"],
            axis("vertex_kinds"),
            axis("hierarchy_kinds")
        ),
    )
    .unwrap();
}

/// RT-ARCH-779: kind bytes index a per-graph table of the kinds in use, in
/// first-use order, with canonical capability flags.
#[test]
fn kind_registry_persists_graph_local_ordinals() {
    let (dir, first, second) = build_typed_graph(ReachabilityScopeContract::Global);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("identity/kinds.json")).unwrap(),
        concat!(
            r#"{"schema":"computwin.graphir.kinds.v1","#,
            r#""vertex_kinds":[{"name":"compute_nic","flags":["endpoint"]}],"#,
            r#""hierarchy_kinds":[{"name":"datacenter","flags":[]},{"name":"hall","flags":[]},"#,
            r#"{"name":"compute","flags":["forwarding_owner","owns_ports"]}]}"#
        )
    );
    assert_eq!(
        std::fs::read(dir.path().join("vertices/kinds.bin")).unwrap(),
        [0, 0]
    );
    let rows = std::fs::read(dir.path().join("identity/hierarchy.bin")).unwrap();
    let kind_bytes: Vec<u8> = rows.chunks_exact(24).map(|row| row[12]).collect();
    assert_eq!(kind_bytes, [0, 1, 2, 2]);

    let graph = FabricGraph::open(dir.path()).unwrap();
    for id in [first, second] {
        let vertex = graph.vertex_by_id(id).unwrap();
        assert_eq!(vertex.node_type(), NodeType::ComputeNic);
        assert_eq!(vertex.kind_name(), "compute_nic");
        assert_eq!(
            vertex.parent_device().unwrap().kind(),
            HierarchyKind::Compute
        );
    }
    for row in hierarchy() {
        let node = graph.hierarchy_node(row.id).unwrap().unwrap();
        assert_eq!(row.kind, node.kind());
        assert_eq!(node.kind_name(), row.kind.name());
    }
}

/// The kind registry schema is v1; any other schema is rejected with the common message.
#[test]
fn the_kind_registry_schema_is_v1_and_any_other_is_rejected() {
    assert_eq!(
        fabric_graph::kinds::KIND_REGISTRY_SCHEMA,
        "computwin.graphir.kinds.v1"
    );
    let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
    let written = kinds_json(dir.path());
    assert_eq!(written["schema"], fabric_graph::kinds::KIND_REGISTRY_SCHEMA);
    FabricGraph::open(dir.path()).expect("a v1 kind registry is read");
    for other in [
        "racktwin.graphir.kinds.v1",
        "computwin.graphir.kinds.v2",
        "computwin.graphir.kinds.v0",
        "",
    ] {
        let mut kinds = written.clone();
        kinds["schema"] = other.into();
        write_kinds_json(dir.path(), &kinds);
        let error = open_error(dir.path()).to_string();
        assert!(
            error.contains(&format!(
                "unsupported kind registry format: found {other}, accepted \
                 computwin.graphir.kinds.v1"
            )),
            "{other:?}: {error}"
        );
    }
}

/// RT-ARCH-779: open rejects every noncanonical or inconsistent kind table.
#[test]
fn kind_registry_rejects_noncanonical_tables() {
    type Mutation = fn(&std::path::Path);
    let cases: [(&str, Mutation, &str); 9] = [
        (
            "built-in flags",
            |dir| {
                let mut kinds = kinds_json(dir);
                kinds["vertex_kinds"][0]["flags"] = serde_json::json!([]);
                write_kinds_json(dir, &kinds);
            },
            "built-in vertex kind compute_nic must carry flags [endpoint]",
        ),
        (
            "unknown flag",
            |dir| {
                let mut kinds = kinds_json(dir);
                kinds["hierarchy_kinds"][1]["flags"] = serde_json::json!(["is_magic"]);
                write_kinds_json(dir, &kinds);
            },
            "hierarchy kind hall has unknown flag 'is_magic'",
        ),
        (
            "duplicate name",
            |dir| {
                let mut kinds = kinds_json(dir);
                kinds["hierarchy_kinds"][1]["name"] = serde_json::json!("datacenter");
                write_kinds_json(dir, &kinds);
            },
            "hierarchy kind datacenter is listed twice",
        ),
        (
            "unused entry",
            |dir| {
                let mut kinds = kinds_json(dir);
                kinds["vertex_kinds"]
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::json!({"name": "leaf_port", "flags": []}));
                write_kinds_json(dir, &kinds);
            },
            "identity/kinds.json vertex kind 1 is unused",
        ),
        (
            "first-use order",
            |dir| {
                let mut kinds = kinds_json(dir);
                kinds["hierarchy_kinds"].as_array_mut().unwrap().swap(0, 1);
                write_kinds_json(dir, &kinds);
                let path = dir.join("identity/hierarchy.bin");
                let mut bytes = std::fs::read(&path).unwrap();
                // Keep every row's kind: datacenter is now 1, hall 0.
                bytes[12] = 1;
                bytes[24 + 12] = 0;
                std::fs::write(&path, bytes).unwrap();
            },
            "hierarchy node 0 kind index 1 breaks the first-use order",
        ),
        (
            "pretty JSON",
            |dir| {
                let kinds = kinds_json(dir);
                std::fs::write(
                    dir.join("identity/kinds.json"),
                    serde_json::to_vec_pretty(&kinds).unwrap(),
                )
                .unwrap();
            },
            "bytes are not the compact canonical serialization",
        ),
        (
            "vertex index at table length",
            |dir| overwrite_u8(&dir.join("vertices/kinds.bin"), 1, 1),
            "vertex 1 kind index 1 is outside identity/kinds.json (1 entries)",
        ),
        (
            "hierarchy index 255",
            |dir| overwrite_u8(&dir.join("identity/hierarchy.bin"), 3 * 24 + 12, 255),
            "hierarchy node 3 kind index 255 is outside identity/kinds.json (3 entries)",
        ),
        (
            "missing registry",
            |dir| std::fs::remove_file(dir.join("identity/kinds.json")).unwrap(),
            "identity/kinds.json",
        ),
    ];
    for (case, mutate, expected) in cases {
        let (dir, _, _) = build_typed_graph(ReachabilityScopeContract::Global);
        // The canonical rewrite helper alone keeps the graph valid.
        write_kinds_json(dir.path(), &kinds_json(dir.path()));
        FabricGraph::open(dir.path()).unwrap();
        mutate(dir.path());
        let error = open_error(dir.path()).to_string();
        assert!(error.contains(expected), "{case}: {error}");
    }
}

/// Rename the registry entry `from` on `axis` to `to` with `flags`, keeping
/// the table canonical (RT-ARCH-779).
fn rename_kind(dir: &std::path::Path, axis: &str, from: &str, to: &str, flags: &[&str]) {
    let mut kinds = kinds_json(dir);
    let entry = kinds[axis]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["name"] == from)
        .unwrap_or_else(|| panic!("{axis} has no kind {from}"));
    entry["name"] = serde_json::json!(to);
    entry["flags"] = serde_json::json!(flags);
    write_kinds_json(dir, &kinds);
}

fn both_ports_domain() -> ReachabilityScopeContract {
    ReachabilityScopeContract::Domains(vec![ReachabilityDomain::new(vec![
        VertexId::from_path("opaque-port-label::uplink-west"),
        VertexId::from_path("another opaque port"),
    ])])
}

/// One untiered switch owning ports `a`, `b` and the hub `hub`, with one
/// forwarding edge from each port to the hub.
fn untiered_forwarding_graph() -> TempDir {
    let dir = TempDir::new().unwrap();
    let owner = HierarchyNodeId::from_stable_name("switch");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "forwarding".into(),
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
                "switch",
            )],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for (path, kind) in [
        ("a", NodeType::GenericPort),
        ("b", NodeType::GenericPort),
        ("hub", NodeType::CrossbarPort),
    ] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(kind, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    let hub = VertexId::from_path("hub");
    for (index, path) in ["a", "b"].iter().enumerate() {
        let port = VertexId::from_path(path);
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(port, hub, index as u16),
                port,
                hub,
                owner,
            )
            .unwrap();
    }
    builder.finish().unwrap();
    FabricGraph::open(dir.path()).unwrap();
    dir
}

/// One leaf-tier switch owning leaf ports `a`, `b`, with global scope.
fn tiered_leaf_graph() -> TempDir {
    let dir = TempDir::new().unwrap();
    let owner = HierarchyNodeId::from_stable_name("leaf");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "leaf".into(),
            num_vertices: 2,
            estimated_edges: 0,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(owner, None, HierarchyKind::Switch, 0, 0, "leaf")
                    .with_switch_tier(Some(fabric_graph::SwitchTierAssignment {
                        ordinal: 0,
                        role: fabric_graph::SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    })),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for path in ["a", "b"] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(NodeType::LeafPort, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    FabricGraph::open(dir.path()).unwrap();
    dir
}

/// RT-ARCH-779: a custom kind name opens with the capabilities it declares.
#[test]
fn renamed_kinds_open_with_their_declared_capabilities() {
    let (dir, first, second) = build_typed_graph(both_ports_domain());
    let before = {
        let graph = FabricGraph::open(dir.path()).unwrap();
        graph
            .reachability_scope()
            .unwrap()
            .domain(0)
            .unwrap()
            .to_vec()
    };
    rename_kind(
        dir.path(),
        "vertex_kinds",
        "compute_nic",
        "uart_port",
        &["endpoint"],
    );
    rename_kind(
        dir.path(),
        "hierarchy_kinds",
        "compute",
        "mcu_board",
        &["forwarding_owner", "owns_ports"],
    );
    let graph = FabricGraph::open(dir.path()).unwrap();
    for id in [first, second] {
        let vertex = graph.vertex_by_id(id).unwrap();
        assert_eq!(vertex.node_type(), NodeType::Other);
        assert_eq!(vertex.kind_name(), "uart_port");
        assert!(vertex.is_endpoint());
        assert_eq!(vertex.tier(), None);
        let parent = vertex.parent_device().unwrap();
        assert_eq!(parent.kind(), HierarchyKind::Other);
        assert_eq!(parent.kind_name(), "mcu_board");
        assert!(parent.owns_ports() && parent.is_forwarding_owner());
    }
    assert_eq!(
        graph.reachability_scope().unwrap().domain(0).unwrap(),
        before.as_slice()
    );
}

/// RT-ARCH-779: open validation follows the declared capability flags.
#[test]
fn capability_flags_drive_open_validation() {
    let open_message = |dir: &TempDir| open_error(dir.path()).to_string();

    let (dir, _, _) = build_typed_graph(both_ports_domain());
    rename_kind(dir.path(), "vertex_kinds", "compute_nic", "uart_port", &[]);
    let error = open_message(&dir);
    assert!(
        error.contains("reachability domain 0 member 0 is not an endpoint vertex"),
        "{error}"
    );

    let (dir, _, _) = build_typed_graph(both_ports_domain());
    rename_kind(dir.path(), "hierarchy_kinds", "compute", "mcu_board", &[]);
    let error = open_message(&dir);
    assert!(
        error.contains("vertex 0 parent 2 kind mcu_board cannot own ports"),
        "{error}"
    );

    const FORWARDING_SHAPE: &str = "logical forwarding must connect one hub to a same-owner port";
    let dir = untiered_forwarding_graph();
    rename_kind(dir.path(), "vertex_kinds", "crossbar_port", "bus_hub", &[]);
    let error = open_message(&dir);
    assert!(error.contains(FORWARDING_SHAPE), "{error}");

    let dir = untiered_forwarding_graph();
    rename_kind(
        dir.path(),
        "hierarchy_kinds",
        "switch",
        "bus_switch",
        &["owns_ports"],
    );
    let error = open_message(&dir);
    assert!(
        error.contains(FORWARDING_SHAPE)
            && error.ends_with(": owner kind bus_switch lacks forwarding_owner"),
        "{error}"
    );

    let dir = tiered_leaf_graph();
    rename_kind(
        dir.path(),
        "vertex_kinds",
        "leaf_port",
        "sensor_port",
        &["endpoint"],
    );
    let error = open_message(&dir);
    assert!(
        error.contains("endpoint vertex 0 has no reachability domain"),
        "{error}"
    );
}

fn vertex_flags(endpoint: bool, forwarding_hub: bool) -> fabric_graph::VertexKindFlags {
    fabric_graph::VertexKindFlags {
        endpoint,
        forwarding_hub,
    }
}

fn hierarchy_flags(forwarding_owner: bool, owns_ports: bool) -> fabric_graph::HierarchyKindFlags {
    fabric_graph::HierarchyKindFlags {
        forwarding_owner,
        owns_ports,
    }
}

/// RT-ARCH-779: a design with device classes outside the datacenter
/// vocabulary (an enclosure of MCU boards and a PSU) builds, persists and
/// reopens in the current format, with no format change.
#[test]
fn custom_kinds_round_trip_through_the_builder_without_a_format_change() {
    use fabric_graph::{HierarchyKindDef, VertexKindDef};
    let enclosure = HierarchyKindDef::custom("enclosure", hierarchy_flags(false, false));
    let board = HierarchyKindDef::custom("mcu_board", hierarchy_flags(true, true));
    let psu = HierarchyKindDef::custom("psu", hierarchy_flags(false, true));
    let uart = VertexKindDef::custom("uart_port", vertex_flags(true, false));
    let hub = VertexKindDef::custom("bus_hub", vertex_flags(false, true));
    let power = VertexKindDef::custom("power_port", vertex_flags(false, false));
    let id = HierarchyNodeId::from_stable_name;
    let hierarchy = vec![
        HierarchyNodeSpec::new(id("dc"), None, HierarchyKind::Datacenter, 0, 0, "dc"),
        HierarchyNodeSpec::new(id("box"), Some(id("dc")), enclosure.clone(), 0, 1, "box"),
        HierarchyNodeSpec::new(id("board-0"), Some(id("box")), board.clone(), 0, 2, "b0"),
        HierarchyNodeSpec::new(id("board-1"), Some(id("box")), board.clone(), 1, 3, "b1"),
        HierarchyNodeSpec::new(id("psu"), Some(id("box")), psu.clone(), 2, 4, "psu"),
    ];
    let uarts = ["board-0/uart", "board-1/uart"].map(VertexId::from_path);
    let dir = TempDir::new().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "custom-kinds".into(),
            num_vertices: 5,
            estimated_edges: 3,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            hierarchy.clone(),
            ReachabilityScopeContract::Domains(vec![ReachabilityDomain::new(uarts.to_vec())]),
        )
        .unwrap();
    for board_name in ["board-0", "board-1"] {
        for (port, kind) in [("uart", &uart), ("hub", &hub)] {
            let path = format!("{board_name}/{port}");
            builder
                .add_vertex(
                    VertexId::from_path(&path),
                    VertexAttrs::new(kind.clone(), path).with_parent_id(id(board_name)),
                )
                .unwrap();
        }
    }
    builder
        .add_vertex(
            VertexId::from_path("psu/power"),
            VertexAttrs::new(power.clone(), "psu/power").with_parent_id(id("psu")),
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    for (index, board_name) in ["board-0", "board-1"].iter().enumerate() {
        let (port, hub_id) = (
            uarts[index],
            VertexId::from_path(&format!("{board_name}/hub")),
        );
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(port, hub_id, 0),
                port,
                hub_id,
                id(board_name),
            )
            .unwrap();
    }
    let cable = EdgeId::from_vertices(uarts[0], uarts[1], 0);
    builder
        .add_edge(
            cable,
            uarts[0],
            uarts[1],
            EdgeAttrs::new("uart-cable", 0, 30),
        )
        .unwrap();
    let metadata = builder.finish().unwrap();
    assert_eq!(metadata.version, fabric_graph::CURRENT_GRAPH_FORMAT_VERSION);

    let graph = FabricGraph::open(dir.path()).unwrap();
    for row in &hierarchy {
        let node = graph.hierarchy_node(row.id).unwrap().unwrap();
        assert_eq!(node.kind_name(), row.kind.name());
        assert_eq!(node.kind_flags(), row.kind.flags());
        assert_eq!(node.kind(), row.kind.kind());
    }
    assert_eq!(
        graph.hierarchy_node(id("psu")).unwrap().unwrap().kind(),
        HierarchyKind::Other
    );
    for (path, kind) in [
        ("board-0/uart", &uart),
        ("board-0/hub", &hub),
        ("board-1/uart", &uart),
        ("board-1/hub", &hub),
        ("psu/power", &power),
    ] {
        let vertex = graph.vertex_by_path(path).unwrap();
        assert_eq!(vertex.node_type(), NodeType::Other, "{path}");
        assert_eq!(vertex.kind_name(), kind.name(), "{path}");
        assert_eq!(vertex.kind_flags(), kind.flags(), "{path}");
    }
    let scope = graph.reachability_scope().unwrap();
    let members: Vec<VertexId> = scope
        .domain(0)
        .unwrap()
        .iter()
        .map(|&index| graph.vertex(index).unwrap().id())
        .collect();
    assert_eq!(members, uarts);
    let failed = graph.fail_cable_by_name("uart-cable").unwrap();
    let failed: Vec<EdgeId> = failed
        .edges
        .iter()
        .map(|index| graph.edge_ids()[index as usize])
        .collect();
    assert_eq!(failed, [cable]);
}

/// RT-ARCH-779: the builder rejects kind definitions the reader would reject.
#[test]
fn builder_rejects_conflicting_and_malformed_kind_definitions() {
    use fabric_graph::VertexKindDef;
    let owner = HierarchyNodeId::from_stable_name("owner");
    let builder_with = |vertices: u64| {
        let dir = TempDir::new().unwrap();
        let mut builder = GraphBuilder::new(dir.path(), metadata(vertices)).unwrap();
        builder
            .set_typed_identity(
                vec![HierarchyNodeSpec::new(
                    owner,
                    None,
                    HierarchyKind::Switch,
                    0,
                    0,
                    "owner",
                )],
                ReachabilityScopeContract::Global,
            )
            .unwrap();
        (dir, builder)
    };
    let add = |builder: &mut GraphBuilder, path: &str, kind: VertexKindDef| {
        builder.add_vertex(
            VertexId::from_path(path),
            VertexAttrs::new(kind, path).with_parent_id(owner),
        )
    };
    let builder_error = |result: fabric_graph::Result<()>| match result {
        Err(GraphError::BuilderError(message)) => message,
        other => panic!("expected BuilderError, got {other:?}"),
    };

    let (_dir, mut builder) = builder_with(2);
    add(
        &mut builder,
        "a",
        VertexKindDef::custom("bus_port", vertex_flags(false, false)),
    )
    .unwrap();
    let message = builder_error(add(
        &mut builder,
        "b",
        VertexKindDef::custom("bus_port", vertex_flags(true, false)),
    ));
    assert!(
        message.contains("vertex kind bus_port is defined with flags [] and [endpoint]"),
        "{message}"
    );

    let (_dir, mut builder) = builder_with(1);
    let message = builder_error(add(
        &mut builder,
        "a",
        VertexKindDef::custom("Bad-Name", vertex_flags(false, false)),
    ));
    assert!(message.contains("vertex kind name 'Bad-Name'"), "{message}");

    let (_dir, mut builder) = builder_with(1);
    let message = builder_error(add(
        &mut builder,
        "a",
        VertexKindDef::custom("compute_nic", vertex_flags(false, false)),
    ));
    assert!(
        message.contains("built-in vertex kind compute_nic must carry flags [endpoint]"),
        "{message}"
    );

    let (_dir, mut builder) = builder_with(257);
    for index in 0..256 {
        add(
            &mut builder,
            &format!("port-{index}"),
            VertexKindDef::custom(format!("kind_{index}"), vertex_flags(false, false)),
        )
        .unwrap();
    }
    let message = builder_error(add(
        &mut builder,
        "port-256",
        VertexKindDef::custom("kind_256", vertex_flags(false, false)),
    ));
    assert!(
        message.contains("vertex kind kind_256 would be kind 257, beyond the 256-kind limit"),
        "{message}"
    );
}
