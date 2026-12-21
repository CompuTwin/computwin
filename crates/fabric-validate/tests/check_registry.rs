use std::collections::BTreeSet;

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
    VertexId,
};
use fabric_validate::{
    production_check_descriptors, run_graph_checks, CheckDescriptor, CheckResult, CheckSeverity,
    GraphCheck, GraphContext, PipelineStage,
};

#[test]
fn production_registry_is_unique_and_complete() {
    let descriptors = production_check_descriptors().collect::<Vec<_>>();
    let names = descriptors
        .iter()
        .map(|descriptor| descriptor.name())
        .collect::<BTreeSet<_>>();

    assert_eq!(
        descriptors.len(),
        names.len(),
        "a production check identity must have exactly one owning descriptor"
    );
    assert_eq!(
        names,
        BTreeSet::from([
            "graph.fabric_only_reachability",
            "graph.full_mesh_reachability",
            "graph.no_bridges",
            "graph.no_partitions",
            "graph.prepared_tier_facts",
            "graph.uniform_degree",
        ])
    );
}

#[test]
fn production_registry_matches_production_graph_checks() {
    let registered = production_check_descriptors()
        .map(|descriptor| descriptor.name())
        .collect::<BTreeSet<_>>();
    let mut executable = BTreeSet::from([fabric_validate::PREPARED_TIER_FACTS_CHECK.name()]);
    for check in fabric_validate::graph::production_graph_checks() {
        executable.insert(check.descriptor().name());
    }

    assert_eq!(
        registered, executable,
        "the advertised registry and the production graph checks must be exactly equal"
    );
}

#[test]
fn framework_failure_name_is_owned_by_the_graph_registry() {
    assert!(
        production_check_descriptors()
            .any(|descriptor| descriptor == fabric_validate::PREPARED_TIER_FACTS_CHECK),
        "prepared graph fact failures are production findings and must be filterable"
    );
}

#[test]
fn fabric_n_minus_1_is_registered_but_not_in_the_default_suite() {
    let name = "graph.fabric_only_n_minus_1_resilience";
    assert!(fabric_validate::graph::ALL_CHECK_DESCRIPTORS
        .iter()
        .any(|descriptor| descriptor.name() == name));
    assert!(!production_check_descriptors().any(|descriptor| descriptor.name() == name));
    assert!(!fabric_validate::graph::production_graph_checks()
        .iter()
        .any(|check| check.descriptor().name() == name));
}

struct MismatchedGraphCheck;

impl GraphCheck for MismatchedGraphCheck {
    fn descriptor(&self) -> CheckDescriptor {
        CheckDescriptor::new("graph.expected_identity", PipelineStage::Graph)
    }

    fn check(&self, _ctx: &GraphContext) -> CheckResult {
        CheckDescriptor::new("structure.forged_identity", PipelineStage::Structure)
            .pass("forged pass")
    }
}

fn two_vertex_graph() -> (FabricGraph, tempfile::TempDir) {
    let directory = tempfile::TempDir::new().expect("create registry-fixture directory");
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: "registry".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
    )
    .expect("create graph builder");
    let hierarchy = (0..2)
        .map(|vertex| {
            HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(&format!("registry-owner-{vertex}")),
                None,
                HierarchyKind::Compute,
                vertex as u32,
                vertex as u32,
                format!("owner-{vertex}"),
            )
        })
        .collect::<Vec<_>>();
    builder
        .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
        .expect("set exact reachability scope");
    for vertex in 0..2 {
        let path = format!("registry-vertex-{vertex}");
        builder
            .add_vertex(
                VertexId::from_path(&path),
                VertexAttrs::new(NodeType::ComputeNic, &path).with_parent_id(
                    HierarchyNodeId::from_stable_name(&format!("registry-owner-{vertex}")),
                ),
            )
            .expect("add vertex");
    }
    builder.vertices_complete().expect("finish vertices");
    let left = VertexId::from_path("registry-vertex-0");
    let right = VertexId::from_path("registry-vertex-1");
    builder
        .add_edge(
            EdgeId::from_vertices(left, right, 0),
            left,
            right,
            EdgeAttrs::new("cable-0".to_string(), 0, 100),
        )
        .expect("add edge");
    builder.finish().expect("finish graph");
    let graph = FabricGraph::open(directory.path()).expect("open graph");
    (graph, directory)
}

#[test]
fn runner_fails_closed_when_a_check_violates_its_descriptor() {
    let (graph, _directory) = two_vertex_graph();
    let checks: Vec<Box<dyn GraphCheck>> = vec![Box::new(MismatchedGraphCheck)];

    let results = run_graph_checks(&checks, &GraphContext { graph: &graph });

    assert_eq!(results.len(), 1);
    let result = &results[0];
    assert_eq!(result.check_name(), "graph.expected_identity");
    assert_eq!(result.stage(), PipelineStage::Graph);
    assert_eq!(result.severity, CheckSeverity::Error);
    assert!(!result.passed);
    assert_eq!(
        result.details.as_ref().map(|details| &details["actual"]),
        Some(&serde_json::json!({
            "check_name": "structure.forged_identity",
            "stage": "structure",
        }))
    );
}
