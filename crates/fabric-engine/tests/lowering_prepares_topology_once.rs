#![cfg(feature = "verilog")]
//! RT-ARCH-760: one lowering prepares the internal topology a fixed small number of times, not
//! once per pass. Preparation is a whole-model traversal (about 4.5 s on hyperscale-200mw), and
//! lowering used to repeat it for the topology check, the obligations, the NVLink hierarchy, the
//! placement projections and its re-check, and the hop bounds.
//!
//! The independent oracle is the number of distinct fabric states lowering has to validate: the
//! internal topology as built (with its coverage obligations and NVLink ownership, one check)
//! and the placed fabric the hop bounds and isolation routes read (a second). Everything else reads one of those.
use fabric_model::internal_topology::topology_preparations;
use std::path::Path;

fn lowering_preparations(design: &str) -> (usize, usize) {
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(design)
        .join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let before = topology_preparations();
    fabric_engine::model_store::physical::build_archive(
        &input,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let build_preparations = topology_preparations() - before;
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let before_expand = topology_preparations();
    let fabric = stored.fabric().unwrap();
    fabric.validate_internal_topology().unwrap();
    let expand_preparations = topology_preparations() - before_expand;
    (build_preparations, expand_preparations)
}

#[test]
fn lowering_an_nvlink_rack_prepares_the_topology_once_per_validated_state() {
    let (build_count, expand_count) = lowering_preparations("nvl72-one-rack");
    assert_eq!(
        build_count, 0,
        "physical archive build must not prepare a flat internal topology ({build_count})"
    );
    assert!(
        expand_count >= 1 && expand_count <= 2,
        "expanded topology validation prepared the topology {expand_count} times"
    );
}

#[test]
fn lowering_with_hop_bounds_prepares_the_topology_once_per_validated_state() {
    let (build_count, expand_count) = lowering_preparations("a100-brownfield-gpu-target");
    assert_eq!(
        build_count, 0,
        "physical archive build must not prepare a flat internal topology ({build_count})"
    );
    assert!(
        expand_count <= 3,
        "expanded topology validation prepared the topology {expand_count} times"
    );
}
