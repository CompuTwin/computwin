#![cfg(feature = "verilog")]
//! RT-ARCH-760: a reachability domain's hop bound reads the lowered model in memory. It used to
//! lower a throwaway GraphIR directory per candidate, encode and reopen (the search itself is
//! under 0.1% of that cost), so every domain on a 1.6M-edge fabric paid a full graph write.
//!
//! The independent oracle is `fabric_graph::graph_builders_created`: no on-disk builder may be
//! created while lowering a design that has reachability domains.
use std::path::Path;

fn design(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(name)
        .join("design.v")
}

#[test]
fn reachability_domains_lower_without_a_graphir_builder() {
    let input = design("a100-brownfield-gpu-target");
    let archive = tempfile::tempdir().unwrap();
    let before = fabric_graph::graph_builders_created();
    fabric_engine::model_store::physical::build_archive(
        &input,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let created = fabric_graph::graph_builders_created() - before;
    assert_eq!(
        created, 0,
        "lowering created {created} on-disk GraphIR builders"
    );
}
