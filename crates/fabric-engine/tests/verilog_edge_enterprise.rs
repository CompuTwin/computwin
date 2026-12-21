#![cfg(feature = "verilog")]
//! The edge and enterprise halls (`edge-modular-90kw`, `enterprise-240kw`) are verified by
//! analysis, not by comparison with a saved expansion (RT-ARCH-809).
//!
//! The wiring, optics, placement and hierarchy are formulas of the design's own parameters (see
//! `support/fam3_small_dc.rs`): computer `c` of a row reaches leaf `c % 2` at port `c / 2`, leaf
//! `L` uplink `k` reaches spine `(L + k) % 2`, the panel faces follow the decimal permutation of
//! the HDL, and the product's own analyses (`validate_materialized`, graph shortest paths, the
//! persistence round trip) run on the built model. Each check is shown to reject deliberately
//! wrong models, including HDL that rotates the uplinks by one.
use serde_json::Value;
use std::fs;

#[path = "support/fam3_small_dc.rs"]
mod small_dc;
use small_dc::Hall;

fn verify(name: &'static str, rows: usize) {
    let hall = Hall::load(name);
    assert!(!hall.structural);
    let native = small_dc::compile(name, rows);
    small_dc::check(&hall, rows, &native);
}

#[test]
fn native_edge_modular_satisfies_its_parameter_derived_structure() {
    verify("edge-modular-90kw", 2);
}

#[test]
fn native_enterprise_satisfies_its_parameter_derived_structure() {
    verify("enterprise-240kw", 2);
}

#[test]
fn one_row_variants_satisfy_the_same_formulas() {
    verify("edge-modular-90kw", 1);
    verify("enterprise-240kw", 1);
}

#[test]
fn deliberately_wrong_models_are_rejected() {
    for (name, rows) in [("edge-modular-90kw", 2), ("enterprise-240kw", 1)] {
        let hall = Hall::load(name);
        let native = small_dc::compile(name, rows);
        small_dc::assert_mutations_rejected(&hall, rows, &native.fabric);
    }
}

#[test]
fn invalid_row_population_and_missing_cable_length_fail_closed() {
    let dir = small_dc::copied("edge-modular-90kw", 3);
    let error = small_dc::compile_path(&dir.path().join("design.v"))
        .err()
        .unwrap();
    assert!(
        format!("{error:#}").contains("rt_error_small_dc_dimensions_or_capacity"),
        "{error:#}"
    );
    let dir = small_dc::copied("edge-modular-90kw", 1);
    let path = dir.path().join("specifications.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let cable = v["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["kind"] == "cable")
        .unwrap();
    cable.as_object_mut().unwrap().remove("facts");
    fs::write(path, v.to_string()).unwrap();
    let error = small_dc::compile_path(&dir.path().join("design.v"))
        .err()
        .unwrap();
    assert!(format!("{error:#}").contains("length"), "{error:#}");
}

#[test]
fn count_preserving_uplink_rotation_mutation_is_detected() {
    let hall = Hall::load("edge-modular-90kw");
    let dir = small_dc::copied("edge-modular-90kw", 1);
    let path = dir.path().join("topologies/edge_enterprise.v");
    let before = fs::read_to_string(&path).unwrap();
    let after = before.replace("((l+k)%SPINES)", "((l+k+1)%SPINES)");
    assert_ne!(after, before);
    fs::write(path, after).unwrap();
    let mutant = small_dc::compile_path(&dir.path().join("design.v")).unwrap();
    // The counts still agree with the formulas; the wiring does not.
    let links = hall.expected_links(1);
    assert_eq!(mutant.fabric.connections.len(), links.len());
    assert_eq!(
        mutant.fabric.connectors.len(),
        2 * hall.expected_cables(1).len()
    );
    assert!(!small_dc::violations(&hall, 1, &mutant.fabric).is_empty());
}
