//! RT-ARCH-814 slice 1a: expanding the block tree reproduces the recursive flattening it replaced,
//! instance for instance, on the native corpus.
//!
//! The comparison is `corpus_checks::block_tree`, shared with the whole-corpus sweep
//! (`fabric-engine/tests/corpus_sweep.rs`, XL lane); this file runs it on a representative subset.
use crate::corpus_checks::{block_tree, representative, sweep_subset};

/// A representative subset: small designs of several topology families.
#[test]
fn expansion_equals_the_recursive_walk_on_representative_designs() {
    let subset = representative(&[
        "minimal-leaf-spine",
        "clos",
        "dragonfly",
        "torus",
        "datacenter",
        "dual-rail-clos",
        "board-pads",
        "cm2-hypercube",
    ]);
    let failures = sweep_subset(
        "block_tree_differential",
        &subset,
        block_tree::EXCLUDED,
        block_tree::run,
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
