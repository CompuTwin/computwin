//! RT-ARCH-056: renaming resolved tiers must not change any persisted typed
//! GraphIR fact. Lowering takes switch port kinds and tier ordinals from the
//! typed resolved tier table, never from a tier's display name, and every
//! resolved tier persists an exact GraphIR ordinal (format 9).
use std::collections::BTreeMap;
use std::path::Path;

use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, NodeType, TopologyMetadata};
use fabric_model::FabricDef;
use tempfile::TempDir;

const CHECKED_PROJECT: &str = "examples/designs/onboarding-checked-resolved/design.v";

fn workspace_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The native checked-resolved project with its two resolved tiers renamed in
/// the persisted tier table and on every switch that names them.
fn expand_with_tier_names(lower: &str, upper: &str) -> FabricDef {
    let mut fabric = crate::phys::build(&workspace_root().join(CHECKED_PROJECT))
        .unwrap()
        .fabric;
    let names: Vec<String> = fabric.switch_tiers.iter().map(|t| t.name.clone()).collect();
    assert_eq!(names, ["leaf", "spine"]);
    let rename = |name: &str| match name {
        "leaf" => lower.to_owned(),
        "spine" => upper.to_owned(),
        other => panic!("unexpected tier {other}"),
    };
    for tier in &mut fabric.switch_tiers {
        tier.name = rename(&tier.name);
    }
    for switch in &mut fabric.switches {
        switch.tier = rename(&switch.tier);
    }
    fabric
}

fn lower(fabric: &FabricDef) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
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
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_graph::ReachabilityScopeContract::Global,
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

/// Port kinds keyed by the owning switch's opaque position in the FabricDef.
fn switch_port_types(fabric: &FabricDef, graph: &FabricGraph) -> BTreeMap<usize, Vec<NodeType>> {
    fabric
        .switches
        .iter()
        .enumerate()
        .map(|(index, switch)| {
            let types = switch
                .ports
                .iter()
                .map(|port| graph.vertex_by_path(&port.path).unwrap().node_type())
                .collect();
            (index, types)
        })
        .collect()
}

#[test]
fn renamed_tiers_lower_to_identical_typed_port_kinds() {
    let canonical = expand_with_tier_names("leaf", "spine");
    let (_canonical_dir, canonical_graph) = lower(&canonical);
    for (lower_name, upper_name) in [
        ("omega", "alpha"),
        ("access", "aggregation"),
        ("T7", "core"),
    ] {
        let renamed = expand_with_tier_names(lower_name, upper_name);
        let (_dir, graph) = lower(&renamed);
        assert_eq!(
            switch_port_types(&renamed, &graph),
            switch_port_types(&canonical, &canonical_graph),
            "tier names {lower_name}/{upper_name} changed persisted port kinds",
        );
    }
    let types = switch_port_types(&canonical, &canonical_graph);
    assert!(types.values().flatten().any(|t| *t == NodeType::LeafPort));
    assert!(types.values().flatten().any(|t| *t == NodeType::SpinePort));
}

#[test]
fn every_resolved_tier_persists_a_format_nine_ordinal() {
    let fabric = expand_with_tier_names("omega", "alpha");
    let (dir, _graph) = lower(&fabric);
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("meta.json")).unwrap()).unwrap();
    assert_eq!(meta["version"], fabric_graph::CURRENT_GRAPH_FORMAT_VERSION);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("identity/switch_tier_names.txt")).unwrap(),
        "omega\nalpha\n",
        "the resolved tier order, with display-only names"
    );
    let ordinals = std::fs::read(dir.path().join("identity/switch_tier_ordinals.bin")).unwrap();
    let tiered = ordinals
        .chunks_exact(8)
        .filter(|row| row[..4] == [1, 0, 0, 0])
        .count();
    assert_eq!(
        tiered,
        fabric.switches.len(),
        "every switch persists an ordinal"
    );
}
