#![cfg(feature = "verilog")]
#[path = "support/datacenter_project.rs"]
mod datacenter_project_support;
use datacenter_project_support::{assert_model, assert_mutations_rejected, variant};

#[test]
fn deliberately_wrong_datacenter_models_are_rejected() {
    assert_mutations_rejected(24);
}

#[test]
fn native_datacenter_row_boundary_independent_endpoint_oracles() {
    for racks in [24, 25] {
        assert_model(racks);
    }
}

#[test]
fn native_datacenter_full_181_racks_and_182_power_rejection() {
    assert_model(181);
    let started = std::time::Instant::now();
    eprintln!("datacenter 182: over-budget compile started");
    let dir = variant(182);
    let archive = tempfile::tempdir().unwrap();
    let error = match fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    ) {
        Err(error) => error,
        Ok(_) => panic!("datacenter 182 must fail power budget"),
    };
    assert!(matches!(
        error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
        Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
    ));
    let message = format!("{error:#}");
    assert!(
        message.contains("200200000000") && message.contains("200000000000"),
        "{message}"
    );
    eprintln!(
        "datacenter 182: exact configured power rejection passed after {:?}",
        started.elapsed()
    );
}
