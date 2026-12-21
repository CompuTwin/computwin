#![cfg(feature = "verilog")]
//! The full OCP OPG256 dual-plane design (backend plus frontend, 896 pairs) is verified by
//! analysis (RT-ARCH-809): the wiring is written as formulas of the authored dimensions
//! (`support/opg256_analysis.rs`), the optics, link rates and reachability domains are derived
//! from the same dimensions, the product's graph distances are compared with an independent
//! formula graph, and every check is shown to reject deliberately wrong designs.
use serde_json::Value;
use std::{fs, path::PathBuf};

include!("support/topology_analysis.rs");
include!("support/opg256_analysis.rs");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const SOURCE: &str = "examples/reference/ocp/opg256-dual-plane-full.structure.yaml";
const PROJECT: &str = "opg256-full";

fn spec(racks: usize) -> opg::Spec {
    opg::Spec {
        style: opg::Style::Generated,
        racks,
        nics: 18,
        frontend: true,
    }
}

fn violations(
    fabric: &fabric_model::FabricDef,
    link_configurations: &std::collections::BTreeMap<
        String,
        fabric_engine::verilog_constraints::ConfiguredCable,
    >,
    sp: &opg::Spec,
) -> Vec<String> {
    let rates = |seg: &str| {
        link_configurations
            .get(seg)
            .map(|c| (c.rate_bps, c.length_nm))
    };
    let mut bad = opg::structure_violations(fabric, sp, Some(&rates));
    // Every cable runs at 30 m.
    for c in &fabric.connections {
        for seg in &c.segment_cable_ids {
            if rates(seg).map(|r| r.1) != Some(Some(30_000_000_000)) {
                bad.push(format!("link {seg} length"));
            }
        }
    }
    let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
    if view.cables.len() != sp.links() {
        bad.push(format!("cables {}", view.cables.len()));
    }
    if view
        .constraint_results
        .iter()
        .any(|c| c.severity == "error")
    {
        bad.push("constraint errors".into());
    }
    if !fabric_trust::validate_materialized(fabric, &view).is_empty() {
        bad.push("materialized validation".into());
    }
    bad
}

fn compile(parameters: Option<Value>) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    let project = root().join("examples/designs").join(PROJECT);
    assert!(
        project.join("design.v").is_file(),
        "the complete original {SOURCE} needs a native project"
    );
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(project.join(file), dir.path().join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = vec![Value::from("design.v")];
    for library in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = project.join(library.as_str().unwrap());
        let name = path.file_name().unwrap().to_str().unwrap();
        fs::copy(&path, dir.path().join("lib").join(name)).unwrap();
        sources.push(format!("lib/{name}").into());
    }
    manifest["sources"] = sources.into();
    let spec = project.join(manifest["specifications"][0].as_str().unwrap());
    fs::copy(spec, dir.path().join("specifications.json")).unwrap();
    manifest["specifications"] = serde_json::json!(["specifications.json"]);
    if let Some(parameters) = parameters {
        manifest["parameters"] = parameters;
    }
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    crate::phys::build(&dir.path().join("design.v"))
}

#[test]
fn opg256_full_satisfies_its_parameter_derived_structure() {
    let sp = spec(8);
    let native = compile(None).unwrap();
    let f = &native.fabric;
    let configs = native.link_configurations();
    // 896 pairs: 512 backend rails, 64 frontend server links, 256 backend and 64 frontend uplinks.
    assert_eq!(sp.links(), 896);
    assert_eq!(violations(f, &configs, &sp), Vec::<String>::new());
    assert_eq!(opg::distance_violations(f, &sp), Vec::<String>::new());
    assert!(f.device_geometry.is_empty(), "no invented device geometry");
    assert!(f
        .computes
        .iter()
        .all(|c| c.part.is_none() && c.position_3d.is_none()));
    assert!(f.switches.iter().all(|s| s.part.is_none()));
    assert!(native.isolation_constraints().findings.is_empty());
    assert!(native.power_budgets().assessments.is_empty());
    // Link rates by class: 400G backend rails, 800G uplinks, 200G frontend server links.
    let mut by_rate = std::collections::BTreeMap::<u64, usize>::new();
    for config in configs.values() {
        *by_rate
            .entry(config.rate_bps.unwrap() / 1_000_000_000)
            .or_default() += 1;
    }
    assert_eq!(
        by_rate,
        std::collections::BTreeMap::from([(200, 64), (400, 512), (800, 320)])
    );
    opg::mutations_are_rejected(f, &sp);
    // A wrong link rate must be noticed.
    let mut slower = configs.clone();
    let key = slower.keys().next().unwrap().clone();
    slower.get_mut(&key).unwrap().rate_bps = Some(100_000_000_000);
    assert!(
        !violations(f, &slower, &sp).is_empty(),
        "link rate mutation must reject"
    );

    let (reopened_stored, reopened) = native.reopen().unwrap();
    assert_eq!(
        serde_json::to_value(&reopened.fabric).unwrap(),
        serde_json::to_value(&native.fabric).unwrap()
    );
    let reopened_configs = crate::phys::link_configurations_of(&reopened_stored);
    assert_eq!(
        violations(&reopened.fabric, &reopened_configs, &sp),
        Vec::<String>::new()
    );

    // Source-free frontend optic mutation and frontend port role mutation must reject.
    for sql in [
        "UPDATE component_specification SET value = replace(value, 'fe_4x200g', 'ocp_1x800g') WHERE value LIKE '%fe_4x200g%'",
        "UPDATE component_specification SET value = replace(value, '\"up\"', '\"fabric\"') WHERE value LIKE '%\"topology_direction\":\"up\"%' OR value LIKE '%\"topology_direction\": \"up\"%'",
    ] {
        let copy = native.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            let changed = db.execute(sql, []).unwrap();
            assert!(changed > 0);
        }
        assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
        crate::phys::reseal(copy.path());
        let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
        assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
    }
}

#[test]
fn opg256_full_rejects_populations_beyond_the_original() {
    for racks in [0, 9] {
        let error = match compile(Some(serde_json::json!({"RACKS": racks}))) {
            Ok(_) => panic!("RACKS={racks} must reject"),
            Err(error) => error,
        };
        assert!(
            format!("{error:#}").contains("rt_error_opg256_racks_must_be_one_to_eight"),
            "{error:#}"
        );
    }
    // A smaller generated population is a different design: it satisfies the seven-rack
    // formulas and is rejected by the eight-rack ones.
    let smaller = compile(Some(serde_json::json!({"RACKS": 7}))).unwrap();
    let smaller_configs = smaller.link_configurations();
    assert_eq!(smaller.fabric.computes.len(), 28);
    assert_eq!(
        violations(&smaller.fabric, &smaller_configs, &spec(7)),
        Vec::<String>::new()
    );
    assert!(
        !violations(&smaller.fabric, &smaller_configs, &spec(8)).is_empty(),
        "seven racks are not the full original"
    );
}
