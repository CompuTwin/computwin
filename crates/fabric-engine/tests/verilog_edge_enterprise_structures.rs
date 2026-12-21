#![cfg(feature = "verilog")]
//! The structural edge and enterprise halls (`edge-modular-structure`, `enterprise-structure`)
//! are verified by analysis, not by comparison with a saved expansion (RT-ARCH-809).
//!
//! They share the wiring formulas of the configured halls (`support/fam3_small_dc.rs`) but author
//! the leaf uplink count (`UPLINKS`) and the leaf panel capacity (`PANEL_POSITIONS`)
//! independently of the populated downlinks, install no optics, and keep the authored spine row
//! position when a variant has fewer rows. The air-cooled enterprise source whose panel
//! connectors contradict its cables stays an expected-invalid design.
use std::collections::BTreeSet;
use std::fs;

#[path = "support/fam3_small_dc.rs"]
mod small_dc;
use small_dc::Hall;

fn verify(name: &'static str, rows: usize) {
    let hall = Hall::load(name);
    assert!(hall.structural);
    let native = small_dc::compile(name, rows);
    small_dc::check(&hall, rows, &native);
}

#[test]
fn edge_structure_satisfies_its_parameter_derived_structure() {
    verify("edge-modular-structure", 2);
}

#[test]
fn enterprise_structure_satisfies_its_parameter_derived_structure() {
    verify("enterprise-structure", 2);
}

#[test]
fn one_row_structures_retain_authored_spine_position_and_unused_inventory() {
    // One row: the spine row stays at its authored position (z = 4800 mm, not rows * 2400 mm),
    // and the leaf panels keep their authored capacity although fewer ports are populated.
    verify("edge-modular-structure", 1);
    verify("enterprise-structure", 1);
    let hall = Hall::load("enterprise-structure");
    assert!(hall.panel_positions > 2 * hall.racks);
    assert!(hall.uplinks > 2 * hall.racks);
}

#[test]
fn deliberately_wrong_structural_models_are_rejected() {
    for (name, rows) in [("edge-modular-structure", 2), ("enterprise-structure", 1)] {
        let hall = Hall::load(name);
        let native = small_dc::compile(name, rows);
        small_dc::assert_mutations_rejected(&hall, rows, &native.fabric);
    }
}

#[test]
fn structural_panel_capacity_cannot_be_replaced_with_populated_downlinks() {
    let dir = small_dc::copied("enterprise-structure", 2);
    let path = dir.path().join("design.v");
    let source = fs::read_to_string(&path)
        .unwrap()
        .replace(".PANEL_POSITIONS(64)", ".PANEL_POSITIONS(20)");
    fs::write(&path, source).unwrap();
    let error = small_dc::compile_path(&path).err().unwrap();
    let text = format!("{error:#}");
    assert!(
        text.contains("width") || text.contains("terminal"),
        "{text}"
    );
}
#[test]
fn invalid_structural_rows_fail_closed() {
    let dir = small_dc::copied("edge-modular-structure", 3);
    let error = small_dc::compile_path(&dir.path().join("design.v"))
        .err()
        .unwrap();
    assert!(format!("{error:#}").contains("rt_error_structural_small_dc_dimensions_or_capacity"));
}

fn air_fixture() -> std::path::PathBuf {
    small_dc::root().join("tests/fixtures/verilog/enterprise-air-source-invalid/design.v")
}

/// The MPO12 uplinks of the air enterprise source land on leaf panels that author LC duplex
/// adapters. The product's mating rule (`MK7:ConnectorMating`) must name exactly the faces the
/// uplink patches and trunks use: faces `10 .. 10 + 2 * 8` on the front and the back of each leaf
/// panel (`air_leaf_rack`: 2 leaves of 8 MPO12 uplinks, `up = back[25:10]`), one leaf panel per
/// row, and nothing else. No corrected adapter inventory is implied.
#[test]
fn air_source_panel_contradiction_is_explicit_not_silently_corrected() {
    const ROWS: usize = 2;
    const LEAVES_PER_RACK: usize = 2;
    const UPLINKS_PER_LEAF: usize = 8;
    const FIRST_UPLINK_FACE: usize = 10;
    let archive = tempfile::tempdir().unwrap();
    let error = fabric_engine::model_store::physical::build_archive(
        &air_fixture(),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("air-cooled panel/uplink contradiction must fail physical archive build");
    let failed_checks = error
        .downcast_ref::<fabric_engine::model_store::physical::FailedChecks>()
        .unwrap_or_else(|| panic!("expected FailedChecks, got: {error:#}"));
    let failed: Vec<_> = failed_checks
        .checks
        .report
        .checks()
        .iter()
        .filter(|row| !row.passed && row.severity == fabric_validate::CheckSeverity::Error)
        .collect();
    assert!(!failed.is_empty());
    assert!(
        failed
            .iter()
            .all(|row| row.check_name() == "MK7:ConnectorMating"),
        "{:?}",
        failed.iter().map(|row| &row.message).collect::<Vec<_>>()
    );
    // Each message names the face and the conductor connector that cannot mate with it.
    let mut named = BTreeSet::new();
    for row in &failed {
        let message = &row.message;
        assert!(
            message.contains("face connector LcDuplex does not mate") && message.contains("Mpo12"),
            "{message}"
        );
        let face = message
            .split(" at ")
            .nth(1)
            .and_then(|rest| rest.split(": face").next())
            .unwrap_or_else(|| panic!("{message}"));
        assert!(named.insert(face.to_owned()), "{face} is reported twice");
    }
    let leaf_panels: Vec<String> = (0..ROWS)
        .map(|r| format!("HALL/rows[{r}]/row/leaf_rack/panel"))
        .collect();
    assert_eq!(leaf_panels.len(), ROWS);
    let uplink_faces = FIRST_UPLINK_FACE..FIRST_UPLINK_FACE + LEAVES_PER_RACK * UPLINKS_PER_LEAF;
    let expected: BTreeSet<String> = leaf_panels
        .iter()
        .flat_map(|panel| {
            uplink_faces
                .clone()
                .flat_map(move |i| [format!("{panel}/front{i}"), format!("{panel}/back{i}")])
        })
        .collect();
    assert_eq!(named, expected);
    assert_eq!(failed.len(), ROWS * 2 * LEAVES_PER_RACK * UPLINKS_PER_LEAF);
}

/// A count-preserving change of the compute trunk permutation keeps every count but moves
/// endpoints, and the formulas see it.
#[test]
fn count_preserving_structural_endpoint_permutation_is_detected() {
    let hall = Hall::load("edge-modular-structure");
    let dir = small_dc::copied("edge-modular-structure", 2);
    let topology = dir.path().join("topologies/edge_enterprise.v");
    let text = fs::read_to_string(&topology).unwrap();
    let mutated = text.replace("(c%2)*(2*RACKS)+c/2", "((c+1)%2)*(2*RACKS)+c/2");
    assert_ne!(text, mutated);
    fs::write(topology, mutated).unwrap();
    let actual = small_dc::compile_path(&dir.path().join("design.v")).unwrap();
    assert_eq!(actual.fabric.computes.len(), 4 * hall.racks * 2);
    assert_eq!(
        actual.fabric.connections.len(),
        hall.expected_links(2).len()
    );
    assert_eq!(
        actual.fabric.connectors.len(),
        2 * hall.expected_cables(2).len()
    );
    assert!(!small_dc::violations(&hall, 2, &actual.fabric).is_empty());
}
