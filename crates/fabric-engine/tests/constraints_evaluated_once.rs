#![cfg(feature = "verilog")]
//! RT-ARCH-760: the Tcl constraint set depends on the elaborated design, not on the port,
//! placement, route or stock candidate, so a search over N candidates evaluates it once.
//!
//! The independent oracle is the candidate count itself: the fixture below has 3 x 3 = 9
//! start-unit assignments, 3 of them infeasible by overlap, so the search lowers more than one
//! candidate; one evaluator run serves them all. A single-candidate design is the baseline.
use fabric_engine::model_store::physical;
use fabric_model::optical::ConstraintMode;
use serde_json::json;
use std::fs;

const HDL: &str = "module design; rack_type rack(); endmodule\n\
(* rt_spec=\"rack.v1\" *) module rack_type; cooler_type cooler(); power_type supply(); endmodule\n\
(* blackbox, rt_spec=\"cooler.v1\" *) module cooler_type; endmodule\n\
(* blackbox, rt_spec=\"power.v1\" *) module power_type; endmodule\n";

fn evaluations_for(script: &str) -> (usize, usize) {
    let source = json!({"title":"fixture", "reference":"fixture", "revision":"1"});
    let height = |h: u64| json!({"rack_units":{"value":{"literal":h},"unit":"rack_units"}});
    let specs = json!({"format":"computwin.specifications.v1","components":[
        {"id":"rack.v1","revision":"1","kind":"rack","source":source,"modes":[],"facts":height(6)},
        {"id":"cooler.v1","revision":"1","kind":"rack_equipment","rack_equipment":{"role":"cooling"},
         "source":source,"modes":[],"facts":height(2)},
        {"id":"power.v1","revision":"1","kind":"rack_equipment","rack_equipment":{"role":"power"},
         "source":source,"modes":[],"facts":height(1)}
    ]});
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), HDL).unwrap();
    fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
               "specifications":["specifications.json"],"constraints":["constraints.tcl"],
               "parameters":{},"parameter_domains":{},"objectives":[]})
        .to_string(),
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    let before = fabric_verilog::constraints::evaluations_started();
    physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let after = fabric_verilog::constraints::evaluations_started();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let candidates = stored.producer["resolution"]["candidates"]
        .as_array()
        .unwrap()
        .len();
    (after - before, candidates)
}

#[test]
fn a_candidate_search_evaluates_the_constraint_set_once() {
    // Only one test in this binary touches the evaluator counter.
    let (single, single_candidates) =
        evaluations_for("set_property RT_ALLOWED_RACK_U {1} [get_cells rack/cooler]\n");
    assert_eq!(single_candidates, 1);
    assert!(
        single <= 2,
        "expected bounded evaluation count, got {single}"
    );
    // The supply sits at U6 or U1..: every allowed cooler start is tried against it.
    let (searched, candidates) = evaluations_for(
        "set_property RT_ALLOWED_RACK_U {1 3 5} [get_cells rack/cooler]\n\
         set_property RT_ALLOWED_RACK_U {2 3 6} [get_cells rack/supply]\n",
    );
    assert!(candidates > 1, "the fixture must search, got {candidates}");
    assert_eq!(
        searched, single,
        "{candidates} candidates ran {searched} evaluations vs {single} baseline"
    );
}

#[test]
fn a_lowering_resolves_port_bindings_once() {
    // gb300-2su authors reachability domains, which read the bindings (hops) besides lowering.
    let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/nvidia-gb300-ai-factory-2su/design.v");
    let before = fabric_engine::verilog_constraints::port_binding_resolutions();
    let (_archive, _built, stored) = crate::phys::build_stored(&design, true).unwrap();
    let resolutions = fabric_engine::verilog_constraints::port_binding_resolutions() - before;
    assert!(
        fabric_engine::term_graph::producer_fact(&stored, "hop_constraints")
            .unwrap()
            .is_some(),
        "fixture must exercise hops"
    );
    assert!(
        resolutions <= 1,
        "{resolutions} flat port binding resolutions in one physical build"
    );
}
