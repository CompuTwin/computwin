//! RT-ARCH-760: R1 and R2 are answered by one traversal of every physical route over one
//! route projection. Each of them used to traverse every route and build its own projection,
//! and keep half the result.

use std::path::Path;

use fabric_verify::invariants::{
    check_all_fabricdef_invariants, check_cable_routing_invariants, route_formula_traversals,
};

fn compiled(design: &str) -> fabric_model::FabricDef {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs");
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &root.join(design).join("design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

#[test]
fn r1_and_r2_traverse_the_routes_and_build_the_projection_once() {
    let fabric = compiled("cutsheet-sample-infer");
    assert!(!fabric.connectors.is_empty());
    let catalog = fabric.connector_profiles().unwrap();

    let traversals = route_formula_traversals();
    let projections = fabric_engine::physical_routes::projection_builds();
    let violations = check_all_fabricdef_invariants(&fabric, &catalog);
    assert!(violations.is_empty(), "{violations:?}");
    // Before: 2 traversals and 2 projections, one per formula check.
    assert_eq!(route_formula_traversals() - traversals, 1);
    assert_eq!(
        fabric_engine::physical_routes::projection_builds() - projections,
        1
    );

    let traversals = route_formula_traversals();
    check_cable_routing_invariants(&fabric, &catalog);
    assert_eq!(route_formula_traversals() - traversals, 1);
}

#[test]
fn one_traversal_still_reports_each_formula_violation() {
    let mut fabric = compiled("cutsheet-sample-infer");
    let catalog = fabric.connector_profiles().unwrap();
    let length = fabric
        .connections
        .iter()
        .position(|connection| connection.length_nm.is_some())
        .expect("a connection with a length");
    let current = fabric.connections[length].length_nm.unwrap();
    fabric.connections[length].length_nm = Some(fabric_model::Length::from_nm(current.nm() + 1));
    let violations = check_all_fabricdef_invariants(&fabric, &catalog);
    assert!(
        violations
            .iter()
            .any(|violation| violation.invariant.starts_with("R1")
                || violation.invariant.starts_with("R2")),
        "{violations:?}"
    );
}
