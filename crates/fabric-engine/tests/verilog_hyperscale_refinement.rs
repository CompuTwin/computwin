#![cfg(feature = "verilog")]
//! The 2GW fixture and the native refinement of `fabric-trust` (RT-ARCH-814 step 4b.3c): the
//! fixture has panels, installed optics, lane groups, breakouts and a terminal template, so its
//! parts are outside the coverage of the native partial refinement and the refinement refuses them
//! by name. The stage changed the fixture and must neither lift nor weaken that refusal.
use fabric_design::{
    root::{StructuralRoot, ROOT_FORMAT},
    specification::SpecificationRegistry,
};
use fabric_trust::native_refinement::{check_direct_inventory, NativeInventoryInputs};
use fabric_verilog::{elaborate::Elaborator, project::Project};
use std::{collections::BTreeMap, fs, path::Path};

/// The outcome of the direct-inventory refinement of the design in `dir` (a staged copy of the
/// fixture with reduced population parameters): the scope it checked, or its refusal.
fn refinement(dir: &Path) -> Result<String, String> {
    let project = Project::load(dir.join("design.v")).map_err(|e| format!("{e:#}"))?;
    let elaborated = Elaborator::default()
        .elaborate(&project, &BTreeMap::new())
        .map_err(|e| format!("{e:#}"))?;
    let root_bytes =
        serde_json::to_vec(&serde_json::json!({"format":ROOT_FORMAT,"design":elaborated})).unwrap();
    let root = StructuralRoot::decode(&root_bytes).unwrap();
    let manifest = serde_json::to_value(&project.manifest).unwrap();
    let manifest = serde_json::from_value(manifest).unwrap();
    let mut components = Vec::new();
    for name in ["specifications.json"] {
        let text = fs::read_to_string(dir.join(name)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        components.extend(value["components"].as_array().unwrap().iter().cloned());
    }
    let specifications = SpecificationRegistry::from_json(
        &serde_json::json!({"format":"computwin.specifications.v1","components":components})
            .to_string(),
    )
    .map_err(|e| format!("{e:#}"))?
    .components;
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &dir.join("design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .map_err(|e| format!("{e:#}"))?;
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path())
        .map_err(|e| format!("{e:#}"))?;
    let stored =
        fabric_engine::model_store::physical::load_primary(&db).map_err(|e| format!("{e:#}"))?;
    let fabric = stored.fabric().map_err(|e| format!("{e:#}"))?;
    let tables = stored.component_tables().map_err(|e| format!("{e:#}"))?;
    let by_id: BTreeMap<String, _> = tables
        .component_bindings
        .keys()
        .map(|k| {
            let bound = fabric_engine::verilog_persistence::bound_from_tables(
                &tables.component_specifications,
                &tables.component_bindings,
                k,
            )
            .unwrap();
            (k.clone(), bound)
        })
        .collect();
    let bindings = tables
        .components
        .iter()
        .map(|(path, id)| (path.clone(), by_id[id].clone()))
        .collect();
    let cables = BTreeMap::new();
    let constraints_val = stored
        .producer
        .get("constraint_evaluation")
        .map(|c| c["root"].clone())
        .or_else(|| {
            stored
                .constraint_declarations()
                .ok()
                .flatten()
                .map(|c| serde_json::to_value(c).unwrap())
        })
        .unwrap_or_else(|| {
            serde_json::json!({
                "encoding": "computwin.constraints.v1",
                "source_documents": [],
                "obligations": []
            })
        });
    let constraints = serde_json::from_value(constraints_val).unwrap();
    let hierarchy_ctx = fabric_engine::term_graph::producer_fact(&stored, "hierarchy_context")
        .map_err(|e| format!("{e:#}"))?
        .unwrap_or_else(|| serde_json::json!({"sibling_order": {}}));
    let orders = serde_json::from_value(hierarchy_ctx["sibling_order"].clone()).unwrap();
    check_direct_inventory(
        NativeInventoryInputs {
            root: &root,
            manifest: &manifest,
            specifications: &specifications,
            constraints: &constraints,
            observed_bindings: &bindings,
            observed_cables: &cables,
            observed_order: &orders,
        },
        &fabric,
    )
    .map(|checked| checked.scope().to_owned())
    .map_err(|e| format!("{e:#}"))
}

#[test]
fn the_2gw_fixture_stays_outside_the_native_refinement() {
    let dir = tempfile::tempdir().unwrap();
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/hyperscale-2gw");
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({
        "HALLS": 2, "FLOORS": 2, "SPINE_HALLS": 2, "ROWS_PER_HALL": 2, "RACKS_PER_ROW": 2,
        "FLOOR_SCOPE": 0, "SPINE_FACES": 128
    });
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 1800, "constraint_commands": 5000000,
        "constraint_memory_bytes": 4294967296u64
    });
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    let error = refinement(dir.path()).unwrap_err();
    // Before and after 4b.3c the refusal is the same: the fixture authors constraints, which the
    // native partial refinement does not cover. (Without constraints it refuses the hierarchy
    // role of the datacenter scope; the panels, optics, lane groups and the terminal template
    // each have their own refusal behind those.)
    assert_eq!(
        error,
        "unsupported refinement coverage: design-authored connector catalog"
    );
}
