#![cfg(feature = "verilog")]
//! RT-ARCH-370: a native design's authored NVLink switch trays are auxiliary
//! NVSwitch enclosures, never fabric tiers. Their typed kind and every fabric
//! tier come from the authored `switch_tier`, and the GraphIR lowering binds
//! every tiered switch to a typed Switch hierarchy node.
use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use fabric_model::{schema::NodeKind, FabricDef, SwitchTierRole};
use std::{collections::BTreeMap, path::Path};

fn compile(project: &str) -> FabricDef {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let design = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(project)
        .join("design.v");
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(&design, archive.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    stored.fabric().unwrap()
}

fn lower(fabric: &FabricDef) -> (tempfile::TempDir, FabricGraph) {
    let dir = tempfile::TempDir::new().unwrap();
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
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

/// Switch paths by hierarchy kind, split into auxiliary and fabric switches.
fn switches_by_kind(fabric: &FabricDef) -> BTreeMap<(String, bool), usize> {
    let kinds: BTreeMap<&str, &NodeKind> = fabric
        .graph_hierarchy
        .iter()
        .map(|node| (node.path.as_str(), &node.kind))
        .collect();
    let mut tally = BTreeMap::new();
    for switch in &fabric.switches {
        let kind = (*kinds[switch.path.as_str()]).clone();
        let auxiliary = fabric.auxiliary_switch_kinds.get(&switch.path);
        if kind == NodeKind::NvSwitch {
            assert_eq!(auxiliary, Some(&NodeKind::NvSwitch), "{}", switch.path);
        }
        *tally
            .entry((format!("{kind:?}"), auxiliary.is_some()))
            .or_default() += 1;
    }
    tally
}

fn tier_table(fabric: &FabricDef) -> Vec<(String, SwitchTierRole)> {
    fabric
        .switch_tiers
        .iter()
        .map(|tier| (tier.name.clone(), tier.role))
        .collect()
}

fn graph_tier_table(graph: &FabricGraph) -> Vec<(String, fabric_graph::SwitchTierRole)> {
    graph
        .switch_tiers()
        .unwrap()
        .into_iter()
        .map(|tier| (tier.name.to_owned(), tier.role))
        .collect()
}

#[test]
fn nvlink_only_rack_has_auxiliary_trays_and_no_fabric_tier() {
    let fabric = compile("nvl72-gb200");
    assert_eq!(
        switches_by_kind(&fabric),
        BTreeMap::from([(("NvSwitch".to_owned(), true), 9)])
    );
    assert!(tier_table(&fabric).is_empty());
    let (_dir, graph) = lower(&fabric);
    assert!(graph_tier_table(&graph).is_empty());
}

#[test]
fn mixed_pod_tiers_only_its_fabric_switches() {
    let fabric = compile("gb200-ai-pod-960kw");
    assert_eq!(
        switches_by_kind(&fabric),
        BTreeMap::from([
            (("Switch".to_owned(), false), 48),
            (("NvSwitch".to_owned(), true), 126),
        ])
    );
    assert_eq!(
        tier_table(&fabric),
        vec![
            ("leaf".to_owned(), SwitchTierRole::Leaf),
            ("spine".to_owned(), SwitchTierRole::Spine),
        ]
    );
    let (_dir, graph) = lower(&fabric);
    assert_eq!(
        graph_tier_table(&graph),
        vec![
            ("leaf".to_owned(), fabric_graph::SwitchTierRole::Leaf),
            ("spine".to_owned(), fabric_graph::SwitchTierRole::Spine),
        ]
    );
}

#[test]
fn clos_without_nvlink_keeps_its_typed_tiers_and_no_auxiliary_switch() {
    let fabric = compile("clos");
    assert_eq!(
        switches_by_kind(&fabric),
        BTreeMap::from([(("Switch".to_owned(), false), 16)])
    );
    assert_eq!(
        tier_table(&fabric),
        vec![
            ("leaf".to_owned(), SwitchTierRole::Leaf),
            ("spine".to_owned(), SwitchTierRole::Spine),
        ]
    );
    lower(&fabric);
}
