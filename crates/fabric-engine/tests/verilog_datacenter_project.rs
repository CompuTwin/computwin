#![cfg(feature = "verilog")]
use crate::datacenter_project_support::{
    assert_model, assert_source_facility_ownership, source, variant,
};
#[test]
fn canonical_datacenter_source_is_an_authored_native_project() {
    let path = source().join("design.v");
    assert!(
        path.is_file(),
        "missing canonical authored datacenter project: {}",
        path.display()
    );
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains("parameter COMPUTE_RACKS = 181"));
    assert!(source().join("design.json").is_file());
}

#[test]
fn native_datacenter_preserves_source_facility_ownership() {
    use fabric_engine::model_store::{self, physical};
    use fabric_model::optical::ConstraintMode;

    let dir = variant(2);
    let entry = dir.path().join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    assert_source_facility_ownership(&fabric, &view, 2);

    let replay = tempfile::tempdir().unwrap();
    assert_eq!(
        physical::rebuild_matching(&entry, replay.path(), ConstraintMode::Strict, &built.seal)
            .unwrap(),
        built.seal
    );
    let sqlite_path = archive.path().join(model_store::MODEL_FILE);
    let mut bytes = std::fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&sqlite_path, &bytes).unwrap();
    assert!(physical::open_sealed(&sqlite_path, &built.seal).is_err());
}

#[test]
fn reusable_constant_packing_covers_rectangles_primes_and_capacity_limits() {
    let dir = tempfile::tempdir().unwrap();
    let header =
        std::fs::read_to_string(source().join("../../../libraries/topologies/exact_packing.vh"))
            .unwrap();
    let mut hdl = "module design;\n`include \"exact_packing.vh\"\n".to_string();
    for (population, width, owners) in [
        (2, 2, 1),
        (24, 24, 3),
        (25, 5, 5),
        (26, 13, 4),
        (45, 15, 6),
        (31, 24, 4),
        (181, 24, 23),
        (182, 24, 23),
        (0, 0, 0),
        (193, 0, 0),
    ] {
        hdl.push_str(&format!(
            "if(rt_exact_row_width({population},24,8)!={width} || rt_row_owner_count({population},rt_exact_row_width({population},24,8),8)!={owners}) begin: case_{population} packing_mismatch fail(); end\n"
        ));
    }
    hdl.push_str("endmodule\n");
    std::fs::write(dir.path().join("design.v"), hdl).unwrap();
    std::fs::write(dir.path().join("exact_packing.vh"), &header).unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"]}"#,
    )
    .unwrap();
    let project = fabric_verilog::project::Project::load(dir.path().join("design.v")).unwrap();
    let design = fabric_verilog::elaborate::Elaborator::default()
        .elaborate(&project, &Default::default())
        .unwrap();
    assert!(design
        .evidence
        .inputs
        .iter()
        .any(|input| input.path.ends_with("exact_packing.vh")));
    // A plausible always-full-row implementation must fail the independent cases.
    let changed = header.replace(
        "rt_exact_row_width=population/rows;",
        "rt_exact_row_width=max_width;",
    );
    assert_ne!(changed, header);
    std::fs::write(dir.path().join("exact_packing.vh"), changed).unwrap();
    let error = fabric_verilog::elaborate::Elaborator::default()
        .elaborate(&project, &Default::default())
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("packing_mismatch"),
        "{error:#}"
    );
}

#[test]
fn native_datacenter_two_rack_independent_endpoint_oracle() {
    assert_model(2);
}

#[test]
fn datacenter_missing_stock_length_and_shared_planes_reject() {
    for mutation in ["length", "isolation"] {
        let dir = variant(2);
        if mutation == "length" {
            let path = dir.path().join("specifications.json");
            let mut specs: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            specs["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["kind"] == "cable")
                .unwrap()["facts"]
                .as_object_mut()
                .unwrap()
                .remove("length")
                .expect("the required stock length is removed");
            std::fs::write(path, specs.to_string()).unwrap();
        } else {
            let path = dir.path().join("constraints.tcl");
            let script = std::fs::read_to_string(&path).unwrap().replace(
                "RT_PLANE_FROM_DOMAIN [get_domains plane$p]",
                "RT_PLANE_FROM_DOMAIN [get_domains plane0]",
            );
            std::fs::write(path, script).unwrap();
        }
        let fail_archive = tempfile::tempdir().unwrap();
        let error = fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            fail_archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("mutated datacenter variant must reject");
        let message = format!("{error:#}");
        assert!(
            message.contains(if mutation == "length" {
                "length"
            } else {
                "plane contract independent_planes"
            }),
            "{message}"
        );
    }
}
