//! RT-ARCH-049: GraphIR lowering consumes complete explicit `PortDef` banks.
//!
//! A scalar port count is redundant cardinality evidence. Lowering must never
//! format endpoint identities from a device path and index; it rejects absent,
//! partial, duplicate, wrong-owner, and count-mismatched banks before any
//! GraphIR row is written.
#![cfg(feature = "graph-lowering")]

use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, ReachabilityScopeContract, TopologyMetadata,
};
use fabric_model::schema::NodeKind;
use fabric_model::{
    ComputeDef, FabricDef, GraphHierarchyNodeDef, PortDef, PortDirection, SwitchDef,
};

fn port(index: u32, path: &str) -> PortDef {
    PortDef {
        index,
        path: path.into(),
        direction: PortDirection::Fabric,
    }
}

fn hierarchy(
    path: &str,
    parent: Option<&str>,
    kind: NodeKind,
    order: u32,
) -> GraphHierarchyNodeDef {
    GraphHierarchyNodeDef {
        local_id: format!("authored-{order}"),
        path: path.into(),
        parent_path: parent.map(Into::into),
        kind,
        logical_plane_ordinal: None,
        sibling_order: order.saturating_sub(1),
        traversal_order: order,
    }
}

/// Opaque identities: no port path is derivable from its owner path.
fn explicit_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("explicit-port-banks");
    fabric.add_switch(SwitchDef {
        name: "display switch".into(),
        path: "sw".into(),
        tier: "leaf".into(),
        num_ports: 2,
        ports: vec![port(0, "switch-alpha"), port(1, "switch-beta")],
        ..SwitchDef::default()
    });
    fabric.add_compute(ComputeDef {
        name: "display compute".into(),
        path: "host".into(),
        num_nics: 1,
        ports: vec![port(0, "host-omega")],
        ..ComputeDef::default()
    });
    fabric.graph_hierarchy = vec![
        hierarchy("root", None, NodeKind::Datacenter, 0),
        hierarchy("sw", Some("root"), NodeKind::Switch, 1),
        hierarchy("host", Some("root"), NodeKind::Compute, 2),
    ];
    fabric
}

/// Lower a valid fabric through the complete exact-capacity contract.
///
/// Rejection of invalid banks by `lower_fabric_to_graph` itself, independent
/// of any capacity plan, is proven against a recording sink by the
/// `graph_lowering` unit tests (`*_rejected_by_lowering_before_any_sink_write`).
fn lower(fabric: &FabricDef) -> Result<(tempfile::TempDir, FabricGraph), String> {
    let directory = tempfile::tempdir().unwrap();
    let cardinality =
        fabric_engine::graph_lowering_cardinality(fabric).map_err(|error| error.to_string())?;
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        directory.path(),
        metadata,
        cardinality.num_cables,
    )
    .map_err(|error| error.to_string())?;
    fabric_engine::lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder)
        .map_err(|error| error.to_string())?;
    builder.finish().map_err(|error| error.to_string())?;
    let graph = FabricGraph::open(directory.path()).map_err(|error| error.to_string())?;
    Ok((directory, graph))
}

/// The cardinality API rejects the invalid bank on its own, so no exact
/// builder (and hence no GraphIR row) can ever be planned for it.
fn assert_rejected(fabric: &FabricDef, needle: &str) {
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric)
        .expect_err("cardinality of an invalid endpoint bank is undefined")
        .to_string();
    assert!(cardinality.contains(needle), "{cardinality}");
    let error = lower(fabric)
        .map(|(_directory, graph)| graph.num_vertices())
        .expect_err("incomplete endpoint evidence must not lower");
    assert!(error.contains(needle), "{error}");
}

#[test]
fn explicit_banks_lower_exactly_one_vertex_per_port_def() {
    let fabric = explicit_fabric();
    let (_directory, graph) = lower(&fabric).expect("complete explicit banks lower");
    for path in ["switch-alpha", "switch-beta", "host-omega"] {
        assert!(graph.vertex_by_path(path).is_some(), "{path}");
    }
    assert!(graph.vertex_by_path("sw.p0").is_none());
    // Bijection: the endpoint vertices are exactly the PortDef paths, one each.
    let mut endpoints: Vec<String> = graph
        .vertices()
        .filter(|vertex| vertex.node_type() != fabric_graph::NodeType::CrossbarPort)
        .map(|vertex| vertex.path().to_string())
        .collect();
    endpoints.sort();
    assert_eq!(endpoints, ["host-omega", "switch-alpha", "switch-beta"]);
}

#[test]
fn count_only_switch_does_not_invent_dot_p_identities() {
    let mut fabric = explicit_fabric();
    fabric.switches[0].ports.clear();
    let outcome = lower(&fabric);
    if let Ok((_directory, graph)) = &outcome {
        assert!(
            graph.vertex_by_path("sw.p0").is_none() && graph.vertex_by_path("sw.p1").is_none(),
            "lowering synthesized display-derived `.pN` port identities"
        );
    }
    assert_rejected(&fabric, "explicit PortDef");
}

#[test]
fn partial_switch_bank_is_rejected() {
    let mut fabric = explicit_fabric();
    fabric.switches[0].ports.truncate(1);
    assert_rejected(&fabric, "explicit PortDef");
}

#[test]
fn surplus_switch_bank_contradicting_num_ports_is_rejected() {
    let mut fabric = explicit_fabric();
    fabric.switches[0].num_ports = 1;
    assert_rejected(&fabric, "explicit PortDef");
}

#[test]
fn duplicate_port_index_is_rejected() {
    let mut fabric = explicit_fabric();
    fabric.switches[0].ports[1].index = 0;
    assert_rejected(&fabric, "duplicate PortDef index");
}

#[test]
fn out_of_range_port_index_is_rejected() {
    let mut fabric = explicit_fabric();
    fabric.switches[0].ports[1].index = 2;
    assert_rejected(&fabric, "outside");
}

#[test]
fn duplicate_port_path_within_a_bank_is_rejected() {
    let mut fabric = explicit_fabric();
    fabric.switches[0].ports[1].path = "switch-alpha".into();
    assert_rejected(&fabric, "duplicate PortDef path");
}

#[test]
fn one_port_path_claimed_by_two_owners_is_rejected() {
    let mut fabric = explicit_fabric();
    fabric.computes[0].ports[0].path = "switch-beta".into();
    assert_rejected(&fabric, "duplicate PortDef path");
}

#[test]
fn empty_port_path_is_rejected() {
    let mut fabric = explicit_fabric();
    fabric.switches[0].ports[0].path.clear();
    assert_rejected(&fabric, "empty PortDef path");
}

#[test]
fn compute_nic_bank_must_match_num_nics() {
    let mut fabric = explicit_fabric();
    fabric.computes[0].num_nics = 2;
    assert_rejected(&fabric, "explicit PortDef");
}

#[test]
fn compute_nvlink_bank_must_match_num_nvlink_ports() {
    let mut fabric = explicit_fabric();
    fabric.computes[0].num_nvlink_ports = 1;
    assert_rejected(&fabric, "explicit PortDef");
}

#[test]
fn grouped_count_only_switch_is_rejected() {
    let mut fabric = explicit_fabric();
    let mut switch = fabric.switches.remove(0);
    switch.ports.clear();
    fabric.groups.push(fabric_model::GroupDef {
        name: "group".into(),
        switches: vec![switch],
        computes: Vec::new(),
    });
    assert_rejected(&fabric, "explicit PortDef");
}
