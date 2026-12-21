#![cfg(feature = "verilog")]
//! The AWS EFA inspired design at reduced and partial rack populations, verified by analysis
//! (RT-ARCH-809): wiring, cable chains, NVLink, placement and constraints are formulas of the
//! population (`support/cloud_analysis.rs`) and each wrong design must be rejected.
use serde_json::Value;
use std::fs;

include!("support/topology_analysis.rs");
include!("support/cloud_analysis.rs");

const SPECIFICATIONS: &str = "examples/designs/aws-efa-inspired/specifications.json";

fn variant(racks: usize) -> tempfile::TempDir {
    cloud::variant(
        "aws-efa-inspired",
        SPECIFICATIONS,
        &[
            "devices/aws_efa.v",
            "topologies/full_bipartite.v",
            "topologies/rotating_tier.v",
            "topologies/edge_enterprise.v",
            "topologies/exact_packing.vh",
        ],
        racks,
    )
}

struct AwsModel {
    fabric: fabric_model::FabricDef,
}

fn check(racks: usize) -> AwsModel {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = variant(racks);
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let spec = cloud::Spec {
        family: cloud::AWS,
        racks,
    };
    assert_eq!(
        cloud::violations(&stored, &spec),
        Vec::<String>::new(),
        "{racks} racks"
    );
    let replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(
            &dir.path().join("design.v"),
            replay.path(),
            ConstraintMode::Strict,
            &built.seal,
        )
        .unwrap(),
        built.seal
    );
    AwsModel {
        fabric: stored.fabric().unwrap(),
    }
}

#[test]
fn aws_efa_reduced_rack_populations_satisfy_their_parameter_derived_structure() {
    for racks in [2, 3] {
        check(racks);
    }
}

/// Nine racks do not split evenly into two rows: the second row holds one rack but shares the
/// first row's template capacity (eight racks of panel faces).
#[test]
fn aws_efa_partial_second_row_preserves_shared_template_capacity() {
    let native = check(9);
    let spec = cloud::Spec {
        family: cloud::AWS,
        racks: 9,
    };
    assert_eq!((spec.width(), spec.rows(), spec.racks_in_row(1)), (8, 2, 1));
    let panels = |row: usize| {
        native
            .fabric
            .panels
            .iter()
            .find(|p| p.id == format!("DC/HALL/rows[{row}]/row/leaf/panel"))
            .unwrap()
            .positions
    };
    assert_eq!((panels(0), panels(1)), (256, 256));
}

#[test]
fn aws_efa_rejects_wrong_wiring_and_persisted_fact_corruption() {
    use fabric_engine::model_store::{self, physical};
    use fabric_model::optical::ConstraintMode;

    let dir = variant(2);
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    cloud::mutations_are_rejected(
        &stored,
        &cloud::Spec {
            family: cloud::AWS,
            racks: 2,
        },
    );
    let sqlite_path = archive.path().join(model_store::MODEL_FILE);
    let mut bytes = fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&sqlite_path, &bytes).unwrap();
    assert!(
        physical::open_sealed(&sqlite_path, &built.seal).is_err(),
        "must reject tampered snapshot"
    );
}
#[test]
fn aws_efa_rejects_populations_outside_the_authored_hall() {
    let authored_guard = |message: &str| {
        message.lines().any(|line| {
            line.starts_with("ERROR: Module `\\rt_error_efa_population_must_fit_authored_hall'")
                && line.ends_with("is not part of the design.")
        })
    };
    for unrelated in [
        "elaboration budget exceeded (rt_error_efa_population_must_fit_authored_hall)",
        "ERROR: Module `\\rt_error_unrelated' is not part of the design.",
        "Generating module rt_error_efa_population_must_fit_authored_hall",
    ] {
        assert!(!authored_guard(unrelated), "unrelated diagnostic accepted");
    }
    let mut diagnostics = Vec::new();
    for racks in [0, 17] {
        let dir = variant(racks);
        let fail_archive = tempfile::tempdir().unwrap();
        let error = fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            fail_archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("out-of-range rack population must reject");
        let message = format!("{error:#}");
        eprintln!("population {racks}: {message}");
        diagnostics.push((racks, message));
    }
    for (racks, message) in diagnostics {
        assert!(
            authored_guard(&message),
            "population {racks} did not reach authored guard: {message}"
        );
    }
}

#[test]
fn aws_efa_rejects_an_oversubscribed_installed_optic_claim() {
    let dir = variant(2);
    let path = dir.path().join("specifications.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let computer = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "aws_efa.computer.v1")
        .unwrap();
    computer["port_capacity_partitions"][0]["capacity_bps"] = serde_json::json!(399000000000u64);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let fail_archive = tempfile::tempdir().unwrap();
    let error = fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        fail_archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .err()
    .expect("oversubscribed optic capacity must reject");
    assert!(format!("{error:#}").contains("capacity"), "{error:#}");
}
