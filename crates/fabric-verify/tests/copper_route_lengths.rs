//! R1/R2 cable-length checks apply to every medium (RT-ARCH-752).
//!
//! Copper is a medium, not the NVLink role. The fixtures are compiled as fiber
//! and their media flipped to copper in memory, so these tests do not depend on
//! which connector shells lowering accepts for copper.

use std::path::Path;

use fabric_model::connector_geometry::default_connector_catalog;
use fabric_model::{CableMedium, FabricDef};
use fabric_verify::invariants::{check_cable_routing_invariants, InvariantViolation};

fn compile(fixture: &str) -> FabricDef {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &root.join(fixture).join("design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("failed to compile {fixture}: {error:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

fn copper(mut fabric: FabricDef) -> FabricDef {
    for connection in &mut fabric.connections {
        connection.medium = CableMedium::Copper;
    }
    for connector in &mut fabric.connectors {
        if connector.medium.is_some() {
            connector.medium = Some(CableMedium::Copper);
        }
    }
    fabric
}

fn length_violations(fabric: &FabricDef) -> Vec<InvariantViolation> {
    check_cable_routing_invariants(fabric, &default_connector_catalog())
        .into_iter()
        .filter(|violation| {
            matches!(
                violation.invariant,
                "R1:ThroughPanelLength" | "R2:DirectLength"
            )
        })
        .collect()
}

fn find<'a>(violations: &'a [InvariantViolation], invariant: &str) -> &'a InvariantViolation {
    violations
        .iter()
        .find(|violation| violation.invariant == invariant)
        .unwrap_or_else(|| panic!("expected {invariant} violation, got {violations:?}"))
}

#[test]
fn copper_direct_cable_length_mismatch_fails_r2() {
    let fiber = compile("tests/fixtures/verilog/direct");
    let fabric = copper(fiber.clone());
    assert!(fabric
        .connectors
        .iter()
        .all(|connector| connector.medium != Some(CableMedium::Fiber)));
    assert_eq!(length_violations(&fabric), Vec::new());

    for mut mutated in [fabric, fiber] {
        mutated.connections[0].length_nm = Some(fabric_model::Length::from_nm(
            mutated.connections[0].length_nm.unwrap().nm() + 1_000_000_000,
        ));
        let violations = length_violations(&mutated);
        let violation = find(&violations, "R2:DirectLength");
        assert!(
            violation.message.contains("!= connection length"),
            "{violation:?}"
        );
    }
}

#[test]
fn copper_mate_pair_length_mismatch_fails_r1() {
    let mut fabric = copper(compile("tests/fixtures/verilog/direct"));
    let mate_key = fabric.connectors[0]
        .mate_key
        .clone()
        .expect("direct cable connectors carry a mate key");
    let mates: Vec<usize> = fabric
        .connectors
        .iter()
        .enumerate()
        .filter(|(_, connector)| connector.mate_key.as_deref() == Some(mate_key.as_str()))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(mates.len(), 2, "{mate_key}");
    assert_eq!(fabric.connectors[mates[0]].length_m, Some(1.0));
    assert_eq!(fabric.connectors[mates[1]].length_m, Some(1.0));
    fabric.connectors[mates[1]].length_m = Some(2.0);

    let violations = length_violations(&fabric);
    let r1 = find(&violations, "R1:ThroughPanelLength");
    assert!(
        r1.message.starts_with(&format!("mate_key '{mate_key}': ")),
        "{r1:?}"
    );
    // Route tracing rejects the disagreeing mate pair for every medium.
    let r2 = find(&violations, "R2:DirectLength");
    assert!(
        r2.message
            .contains("cannot validate exact physical cable routes"),
        "{r2:?}"
    );
}

#[test]
fn copper_through_panel_length_mismatch_fails_r1() {
    let fabric = copper(compile("tests/fixtures/verilog/single-panel-route"));
    assert_eq!(length_violations(&fabric), Vec::new());
    assert_eq!(fabric.connections.len(), 1);
    assert_eq!(fabric.connections[0].length_nm.unwrap().nm(), 7000000000);

    let mut longer = fabric.clone();
    longer.connections[0].length_nm = Some(fabric_model::Length::from_nm(8000000000));
    let violations = length_violations(&longer);
    let r1 = find(&violations, "R1:ThroughPanelLength");
    assert!(
        r1.message
            .contains("length 8 m != traced segments 1 m + 5 m + 1 m = 7 m"),
        "{r1:?}"
    );
}
