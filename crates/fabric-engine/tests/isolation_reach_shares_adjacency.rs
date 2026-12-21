#![cfg(feature = "verilog")]
//! RT-ARCH-760: the planes of a contract read one index over the fabric's connections. Each plane
//! used to rebuild a string-keyed map over every connection (8 planes on a 1.7M-edge fabric: 8
//! full builds per compile, encode and admit).
//!
//! The independent oracle is the pair of counters in `verilog_isolation`: topology indexes built
//! against planes derived from a domain. `a100-brownfield-gpu-target` derives several planes, so
//! shared indexes build strictly fewer than derivations.
use std::path::Path;

#[test]
fn derived_planes_share_one_topology_index_per_validation() {
    use fabric_engine::verilog_isolation::{analyze_contracts, ClosureRule};
    let input = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/a100-brownfield-gpu-target/design.v");
    let (builds_before, _) = fabric_engine::verilog_isolation::isolation_reach_counts();
    let built = crate::phys::build(&input).unwrap();
    let (archive_builds, _) = fabric_engine::verilog_isolation::isolation_reach_counts();
    assert_eq!(
        archive_builds - builds_before,
        0,
        "physical::build_archive must not construct a flat Topology index"
    );

    let constraints = built.stored.constraint_declarations().unwrap().unwrap();
    let (builds_before, derivations_before) =
        fabric_engine::verilog_isolation::isolation_reach_counts();
    analyze_contracts(
        &built.components,
        &constraints,
        &built.fabric,
        ClosureRule::Claim,
    )
    .unwrap();
    let (builds, derivations) = fabric_engine::verilog_isolation::isolation_reach_counts();
    let (builds, derivations) = (builds - builds_before, derivations - derivations_before);
    assert!(
        derivations >= 4,
        "the design derives several planes ({derivations})"
    );
    assert!(
        builds * 2 <= derivations,
        "{builds} topology builds for {derivations} derived planes"
    );
}
