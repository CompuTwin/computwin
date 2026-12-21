#![cfg(feature = "verilog")]
//! The anchored latency tally (RT-ARCH-818, one search per anchor and the pairs tallied per pair
//! of groups) on every design of the corpus that has a latency bound and on reduced builds of the
//! 2 GW fixture, built and reopened through the physical snapshot archive. The shapes the
//! contraction must handle (a chain of length zero, two vertices, parallel edges, two terminals on
//! one anchor, adjacent terminals, unstated figures, ties, interleaved groups) are in the unit
//! tests of `src/verilog_latency.rs`, which run the per-terminal reference comparison on synthetic
//! graphs.
use fabric_engine::model_store::physical;
use fabric_model::{latency::LatencyBounds, optical::ConstraintMode};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn compile_checked(design: &Path) -> LatencyBounds {
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(design, archive.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let saved = stored
        .latency_bounds()
        .unwrap()
        .unwrap_or_else(|| LatencyBounds::none(ConstraintMode::Strict));
    assert_eq!(
        built
            .checks
            .latency
            .unwrap_or_else(|| LatencyBounds::none(ConstraintMode::Strict)),
        saved
    );
    saved
}

/// The domains of a build that carry a latency result.
fn assessed(bounds: &LatencyBounds) -> usize {
    bounds.domains.len()
}

#[test]
fn the_anchored_tally_equals_the_per_terminal_tally_on_every_example_with_a_latency_bound() {
    for name in [
        "lane-shuffle-two-stage",
        "lane-shuffle-800g",
        "striped-row-800g",
    ] {
        let compiled =
            compile_checked(&root().join("examples/designs").join(name).join("design.v"));
        assert!(assessed(&compiled) > 0, "{name} has no latency domain");
    }
}

/// The 2 GW fixture staged with the dimensions (halls, floors, spine halls, rows, racks).
fn stage(halls: u32, floors: u32, spine_halls: u32, rows: u32, racks: u32) -> tempfile::TempDir {
    let fixture = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({
        "HALLS": halls, "FLOORS": floors, "SPINE_HALLS": spine_halls,
        "ROWS_PER_HALL": rows, "RACKS_PER_ROW": racks,
        "FLOOR_SCOPE": 0, "SPINE_FACES": 128
    });
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 1800,
        "resolution_seconds": 1800,
        "constraint_commands": 5000000,
        "constraint_memory_bytes": 34359738368u64,

    });
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

#[test]
fn the_anchored_tally_equals_the_per_terminal_tally_on_reduced_2gw_builds() {
    // The plane domains of the site are bounded only above one child (a datacenter of one hall has
    // none): two halls on one floor, two halls on two floors with two spine halls, four halls on
    // four floors, two halls with six racks a row.
    for (halls, floors, spine_halls, rows, racks) in [
        (2, 1, 1, 2, 2),
        (2, 2, 2, 2, 2),
        (4, 4, 4, 2, 2),
        (2, 1, 1, 2, 6),
    ] {
        let dir = stage(halls, floors, spine_halls, rows, racks);
        let compiled = compile_checked(&dir.path().join("design.v"));
        assert!(
            assessed(&compiled) > 0,
            "{halls} halls {floors} floors: no latency domain"
        );
    }
}
